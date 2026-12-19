use crate::payload::{read_info, Manifest, ICON_ENTRY};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use zip::ZipArchive;

/// A window over a part of a file, so the zip reader can work on the payload only.
pub struct SubFile {
    file: File,
    start: u64,
    len: u64,
    pos: u64,
}

impl SubFile {
    pub fn new(file: File, start: u64, len: u64) -> Self {
        SubFile { file, start, len, pos: 0 }
    }
}

impl Read for SubFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let remaining = (self.len - self.pos) as usize;
        let want = buf.len().min(remaining);
        self.file.seek(SeekFrom::Start(self.start + self.pos))?;
        let n = self.file.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SubFile {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let new = match from {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => self.len as i128 + n as i128,
            SeekFrom::Current(n) => self.pos as i128 + n as i128,
        };
        if new < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = new as u64;
        Ok(self.pos)
    }
}

/// An opened generated app: manifest + random access to its files.
pub struct PackedApp {
    pub manifest: Manifest,
    archive: ZipArchive<SubFile>,
    names: HashSet<String>,
    lower: HashMap<String, String>,
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = (b[i + 1] as char).to_digit(16);
            let l = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl PackedApp {
    /// Open the payload of `exe`. `Ok(None)` if the executable carries no app.
    pub fn open(exe: &Path) -> Result<Option<PackedApp>, String> {
        let info = match read_info(exe)? {
            Some(i) => i,
            None => return Ok(None),
        };
        let file = File::open(exe).map_err(|e| e.to_string())?;
        let sub = SubFile::new(file, info.zip_offset, info.zip_len);
        let archive = ZipArchive::new(sub).map_err(|_| "بيانات التطبيق تالفة.".to_string())?;
        let names: HashSet<String> = archive.file_names().map(|s| s.to_string()).collect();
        let lower = names.iter().map(|n| (n.to_lowercase(), n.clone())).collect();
        Ok(Some(PackedApp { manifest: info.manifest, archive, names, lower }))
    }

    /// Map a request path (as sent by the webview) to a file name inside the archive.
    pub fn lookup(&self, request_path: &str) -> Option<String> {
        let no_query = request_path.split(['?', '#']).next().unwrap_or("");
        let decoded = percent_decode(no_query).replace('\\', "/");
        let mut p = decoded.trim_start_matches('/').to_string();
        if p.split('/').any(|s| s == "..") {
            return None;
        }
        if p.is_empty() {
            p = self.manifest.entry.clone();
        } else if p.ends_with('/') {
            p.push_str("index.html");
        }
        if p.starts_with(".h2a/") {
            return None;
        }
        if self.names.contains(&p) {
            return Some(p);
        }
        self.lower.get(&p.to_lowercase()).cloned()
    }

    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut f = self.archive.by_name(name).ok()?;
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    pub fn icon_png(&mut self) -> Option<Vec<u8>> {
        if !self.manifest.has_icon {
            return None;
        }
        self.read(ICON_ENTRY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_percent_sequences() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%D8%A8%D8%B7%D8%A7%D9%82%D8%A9.png"), "بطاقة.png");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("x%4"), "x%4");
        assert_eq!(percent_decode("x%41"), "xA");
    }
}
