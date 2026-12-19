use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_FILES: usize = 20_000;
pub const MAX_BYTES: u64 = 1 << 30; // 1 GiB

#[derive(Clone, Debug)]
pub struct SourceFile {
    /// Path inside the archive, always with `/`.
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
}

#[derive(Debug)]
pub struct Collected {
    pub files: Vec<SourceFile>,
    /// Entry page inside the archive (the HTML the user picked).
    pub entry: String,
    pub total: u64,
}

const SKIP_DIRS: [&str; 6] = [".git", "node_modules", ".svn", ".hg", "$recycle.bin", "system volume information"];
const SKIP_FILES: [&str; 3] = ["desktop.ini", "thumbs.db", ".ds_store"];
const SKIP_EXT: [&str; 5] = ["exe", "msi", "lnk", "tmp", "h2a-tmp"];

/// Collect the files to embed. With `include_folder == false` only the HTML itself is packed.
pub fn collect_files(html: &Path, include_folder: bool, exclude: &[PathBuf]) -> Result<Collected, String> {
    let meta = fs::metadata(html).map_err(|_| "ملف HTML غير موجود.".to_string())?;
    if !meta.is_file() {
        return Err("المسار المختار ليس ملفًا.".into());
    }
    let file_name = html
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or("اسم الملف غير صالح.")?;

    if !include_folder {
        return Ok(Collected {
            files: vec![SourceFile { rel: file_name.clone(), abs: html.to_path_buf(), size: meta.len() }],
            entry: file_name,
            total: meta.len(),
        });
    }

    let root = html.parent().ok_or("تعذّر تحديد مجلد الملف.")?.to_path_buf();
    let exclude: Vec<PathBuf> = exclude.iter().map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone())).collect();

    let mut files: Vec<SourceFile> = Vec::new();
    let mut total: u64 = 0;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let lname = name.to_lowercase();
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&lname.as_str()) {
                    stack.push(path);
                }
                continue;
            }
            if SKIP_FILES.contains(&lname.as_str()) {
                continue;
            }
            let ext = lname.rsplit('.').next().unwrap_or("");
            let is_chosen = path == html;
            if !is_chosen && lname.contains('.') && SKIP_EXT.contains(&ext) {
                continue;
            }
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if exclude.contains(&canon) {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            total += size;
            if total > MAX_BYTES || files.len() >= MAX_FILES {
                return Err("حجم الملفات كبير جدًا (أكثر من 1 غيغابايت أو 20 ألف ملف). \
ضع ملف HTML والملفات التي يحتاجها وحدها في مجلد خاص، ثم أعد المحاولة."
                    .into());
            }
            let rel = path
                .strip_prefix(&root)
                .map_err(|_| "خطأ في مسار الملف.".to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            files.push(SourceFile { rel, abs: path, size });
        }
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(Collected { files, entry: file_name, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_folder_and_skips_junk() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        fs::write(p.join("index.html"), "<html></html>").unwrap();
        fs::create_dir_all(p.join("css")).unwrap();
        fs::write(p.join("css/style.css"), "body{}").unwrap();
        fs::create_dir_all(p.join("node_modules/x")).unwrap();
        fs::write(p.join("node_modules/x/big.js"), "x").unwrap();
        fs::write(p.join("setup.exe"), "MZ").unwrap();
        fs::write(p.join("out.dat"), "zzz").unwrap();

        let c = collect_files(&p.join("index.html"), true, &[p.join("out.dat")]).unwrap();
        let names: Vec<_> = c.files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(names, vec!["css/style.css", "index.html"]);
        assert_eq!(c.entry, "index.html");

        let single = collect_files(&p.join("index.html"), false, &[]).unwrap();
        assert_eq!(single.files.len(), 1);
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(collect_files(Path::new("/definitely/not/here.html"), false, &[]).is_err());
    }
}
