use crate::collect::SourceFile;
use crate::mime::should_store;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

pub const MAGIC: &[u8; 8] = b"H2APAYLD";
pub const TRAILER_LEN: u64 = 16;
/// Name of the icon inside the archive.
pub const ICON_ENTRY: &str = ".h2a/icon.png";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    /// Name shown in the window title.
    pub name: String,
    /// Stable id (used for the private WebView data folder).
    pub id: String,
    /// Entry page inside the archive.
    pub entry: String,
    /// True if the archive contains `ICON_ENTRY`.
    pub has_icon: bool,
}

/// Location of the payload inside an executable.
#[derive(Debug, Clone)]
pub struct PayloadInfo {
    pub manifest: Manifest,
    pub zip_offset: u64,
    pub zip_len: u64,
}

/// Read the trailer of `exe` and return the payload location, if any.
pub fn read_info(exe: &Path) -> Result<Option<PayloadInfo>, String> {
    let mut f = File::open(exe).map_err(|e| format!("تعذّر فتح الملف: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len < TRAILER_LEN {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(len - TRAILER_LEN)).map_err(|e| e.to_string())?;
    let mut tr = [0u8; 16];
    f.read_exact(&mut tr).map_err(|e| e.to_string())?;
    if &tr[8..] != MAGIC {
        return Ok(None);
    }
    let payload_len = u64::from_le_bytes(tr[..8].try_into().unwrap());
    if payload_len < 4 || payload_len > len - TRAILER_LEN {
        return Err("بيانات التطبيق تالفة.".into());
    }
    let start = len - TRAILER_LEN - payload_len;
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut ml = [0u8; 4];
    f.read_exact(&mut ml).map_err(|e| e.to_string())?;
    let mlen = u32::from_le_bytes(ml) as u64;
    if 4 + mlen > payload_len || mlen > 1_000_000 {
        return Err("بيانات التطبيق تالفة.".into());
    }
    let mut buf = vec![0u8; mlen as usize];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let manifest: Manifest = serde_json::from_slice(&buf).map_err(|_| "بيانات التطبيق تالفة.".to_string())?;
    Ok(Some(PayloadInfo { manifest, zip_offset: start + 4 + mlen, zip_len: payload_len - 4 - mlen }))
}

pub fn has_payload(exe: &Path) -> bool {
    matches!(read_info(exe), Ok(Some(_)))
}

fn tmp_path(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_owned();
    s.push(".h2a-tmp");
    PathBuf::from(s)
}

fn write_zip(
    path: &Path,
    files: &[SourceFile],
    icon_png: Option<&[u8]>,
    progress: &mut dyn FnMut(u64, u64),
) -> io::Result<()> {
    let out = File::create(path)?;
    let mut zw = zip::ZipWriter::new(BufWriter::new(out));
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let total: u64 = files.iter().map(|f| f.size).sum::<u64>().max(1);
    let mut done: u64 = 0;

    if let Some(png) = icon_png {
        zw.start_file(ICON_ENTRY, stored.clone())?;
        zw.write_all(png)?;
    }
    let mut buf = vec![0u8; 256 * 1024];
    for f in files {
        let opt = if should_store(&f.rel) { stored.clone() } else { deflated.clone() };
        zw.start_file(f.rel.as_str(), opt)?;
        let mut src = File::open(&f.abs)?;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            zw.write_all(&buf[..n])?;
            done += n as u64;
            progress(done.min(total), total);
        }
    }
    let mut inner = zw.finish()?;
    inner.flush()?;
    Ok(())
}

/// Append manifest + zip + trailer to `target` (a copy of the HTML2App executable).
pub fn append_payload(
    target: &Path,
    manifest: &Manifest,
    files: &[SourceFile],
    icon_png: Option<&[u8]>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    if has_payload(target) {
        return Err("الملف الهدف يحتوي على تطبيق بالفعل.".into());
    }
    let tmp = tmp_path(target);
    let result = (|| -> Result<(), String> {
        write_zip(&tmp, files, icon_png, progress).map_err(|e| format!("تعذّر إنشاء حزمة الملفات: {e}"))?;
        let manifest_json = serde_json::to_vec(manifest).map_err(|e| e.to_string())?;
        let zip_len = fs::metadata(&tmp).map_err(|e| e.to_string())?.len();
        let payload_len = 4 + manifest_json.len() as u64 + zip_len;
        let out = OpenOptions::new()
            .append(true)
            .open(target)
            .map_err(|e| format!("تعذّر الكتابة في الملف الهدف: {e}"))?;
        let mut w = BufWriter::new(out);
        let werr = |e: io::Error| format!("تعذّر الكتابة في الملف الهدف: {e}");
        w.write_all(&(manifest_json.len() as u32).to_le_bytes()).map_err(werr)?;
        w.write_all(&manifest_json).map_err(werr)?;
        let mut z = File::open(&tmp).map_err(|e| e.to_string())?;
        io::copy(&mut z, &mut w).map_err(werr)?;
        w.write_all(&payload_len.to_le_bytes()).map_err(werr)?;
        w.write_all(MAGIC).map_err(werr)?;
        w.flush().map_err(werr)?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::collect_files;
    use crate::packed::PackedApp;

    fn fake_exe(dir: &Path) -> PathBuf {
        let p = dir.join("viewer.exe");
        fs::write(&p, b"MZ-fake-exe-bytes".repeat(100)).unwrap();
        p
    }

    #[test]
    fn plain_exe_has_no_payload() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_exe(dir.path());
        assert!(read_info(&exe).unwrap().is_none());
        assert!(!has_payload(&exe));
    }

    #[test]
    fn roundtrip_payload() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("site");
        fs::create_dir_all(src.join("css")).unwrap();
        fs::write(src.join("index.html"), "<h1>مرحبا</h1>".repeat(50)).unwrap();
        fs::write(src.join("css/Style.css"), "body{color:red}").unwrap();
        fs::write(src.join("photo.png"), vec![7u8; 5000]).unwrap();

        let exe = fake_exe(dir.path());
        let original = fs::read(&exe).unwrap();
        let c = collect_files(&src.join("index.html"), true, &[]).unwrap();
        let manifest = Manifest {
            name: "بطاقة Visite".into(),
            id: crate::make_id("بطاقة Visite"),
            entry: c.entry.clone(),
            has_icon: true,
        };
        let icon = crate::icon::default_icon("x").unwrap();
        let mut last = (0, 0);
        append_payload(&exe, &manifest, &c.files, Some(&icon), &mut |d, t| last = (d, t)).unwrap();
        assert_eq!(last.0, last.1);
        assert!(!tmp_path(&exe).exists(), "temp file must be removed");

        // original bytes untouched
        let after = fs::read(&exe).unwrap();
        assert_eq!(&after[..original.len()], &original[..]);
        assert!(has_payload(&exe));
        // appending twice is refused
        assert!(append_payload(&exe, &manifest, &c.files, None, &mut |_, _| {}).is_err());

        let mut app = PackedApp::open(&exe).unwrap().expect("payload");
        assert_eq!(app.manifest, manifest);
        let html = app.lookup("/").expect("entry");
        assert_eq!(html, "index.html");
        assert_eq!(app.read(&html).unwrap(), "<h1>مرحبا</h1>".repeat(50).into_bytes());
        // percent-decoding + case-insensitive match
        let css = app.lookup("/css/style.css?v=3").expect("css");
        assert_eq!(css, "css/Style.css");
        assert_eq!(app.read(&css).unwrap(), b"body{color:red}");
        assert_eq!(app.read("photo.png").unwrap(), vec![7u8; 5000]);
        assert_eq!(app.icon_png().unwrap(), icon);
        assert!(app.lookup("/missing.js").is_none());
        assert!(app.lookup("/../secret").is_none());
        assert!(app.lookup("/.h2a/icon.png").is_none());
    }

    #[test]
    fn truncated_payload_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_exe(dir.path());
        let mut bytes = fs::read(&exe).unwrap();
        bytes.extend_from_slice(&u64::MAX.to_le_bytes());
        bytes.extend_from_slice(MAGIC);
        fs::write(&exe, bytes).unwrap();
        assert!(read_info(&exe).is_err());
    }
}
