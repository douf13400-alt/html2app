//! Runtime of a generated app: serves the packed files to a WebView window.

use html2app_core::{icon, mime::mime_for, PackedApp};
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::http::{Request, Response};
use tauri::image::Image;
use tauri::webview::DownloadEvent;
use tauri::{Url, Webview, WebviewUrl, WebviewWindowBuilder};

const SCHEME: &str = "appfs";

/// Runs in every page of the generated app. Downloads made with <a download> + blob:
/// are sent to Rust, which saves them in the Downloads folder.
const DOWNLOAD_BRIDGE: &str = r#"
(function () {
  if (window.__h2aDownloads) return;
  window.__h2aDownloads = true;
  document.addEventListener('click', function (e) {
    var a = e.target && e.target.closest ? e.target.closest('a[download]') : null;
    if (!a || !a.href || a.href.indexOf('blob:') !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    var name = a.getAttribute('download') || 'download';
    fetch(a.href)
      .then(function (r) { return r.blob(); })
      .then(function (blob) {
        return new Promise(function (resolve, reject) {
          var fr = new FileReader();
          fr.onload = function () { resolve(String(fr.result).split(',')[1] || ''); };
          fr.onerror = reject;
          fr.readAsDataURL(blob);
        });
      })
      .then(function (b64) {
        return window.__TAURI__.core.invoke('save_download', { name: name, data: b64 });
      })
      .then(function (path) { alert('تم حفظ الملف في:\n' + path); })
      .catch(function (err) { alert('تعذّر حفظ الملف: ' + err); });
  }, true);
})();
"#;

#[tauri::command]
fn save_download(name: String, data: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    let dir = downloads_dir().ok_or("تعذّر إيجاد مجلد التحميلات")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe = html2app_core::safe_file_name(&name);
    let base = std::path::Path::new(&safe);
    let stem = base.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
    let ext = base.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    let mut path = dir.join(&safe);
    let mut i = 1;
    while path.exists() {
        path = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

pub fn run(context: tauri::Context, app: PackedApp) {
    let manifest = app.manifest.clone();
    let shared = Arc::new(Mutex::new(app));
    let window_icon = shared
        .lock()
        .ok()
        .and_then(|mut a| a.icon_png())
        .and_then(|png| icon::png_to_rgba(&png));

    let proto = shared.clone();
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            save_download, db_get, db_save, db_prerestore, license_status,
            license_activate, printers_list, print_receipt, print_labels
        ])
        .register_asynchronous_uri_scheme_protocol(SCHEME, move |_ctx, request, responder| {
            let shared = proto.clone();
            // Decompressing can be slow for big files: never block the UI thread.
            std::thread::spawn(move || responder.respond(handle(&shared, &request)));
        })
        .setup(move |app| {
            let mut url = Url::parse(&format!("{SCHEME}://localhost/")).expect("valid url");
            if let Ok(mut seg) = url.path_segments_mut() {
                seg.clear();
                seg.extend(manifest.entry.split('/'));
            }
            let mut builder = WebviewWindowBuilder::new(app, "app", WebviewUrl::CustomProtocol(url))
                .title(&manifest.name)
                .inner_size(1100.0, 760.0)
                .min_inner_size(360.0, 300.0)
                .center()
                .initialization_script(DOWNLOAD_BRIDGE)
                .on_download(on_download);
            // Private storage per app (localStorage, cookies...), so two apps never share data.
            if let Some(dir) = data_dir(&manifest.id) {
                builder = builder.data_directory(dir);
            }
            let window = builder.build()?;
            if let Some((rgba, w, h)) = window_icon {
                let _ = window.set_icon(Image::new_owned(rgba, w, h));
            }
            Ok(())
        })
        .run(context);
    if let Err(e) = result {
        eprintln!("{e}");
    }
}

/// WebView2/WRY does not save blob: downloads by itself inside a custom window.
/// We take the request and save the file into the user's Downloads folder.
fn on_download(_webview: Webview, event: DownloadEvent<'_>) -> bool {
    if let DownloadEvent::Requested { destination, .. } = event {
        if let (Some(dir), Some(name)) = (downloads_dir(), destination.file_name().map(|n| n.to_owned())) {
            let _ = std::fs::create_dir_all(&dir);
            *destination = dir.join(name);
        }
    }
    true
}

/// The file `data/easystore.json` next to the generated exe (same place as the Tauri build).
fn data_file() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("مسار البرنامج غير متوفر")?.join("data");
    Ok(dir.join("easystore.json"))
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[tauri::command]
fn db_get() -> Result<serde_json::Value, String> {
    let path = data_file()?;
    if !path.exists() {
        return Ok(serde_json::json!({ "exists": false, "data": null }));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let data: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "exists": true, "data": data }))
}

#[tauri::command]
fn db_save(data_json: String) -> Result<(), String> {
    write_atomic(&data_file()?, data_json.as_bytes())
}

/// Keep a copy of the current data before a backup is restored.
#[tauri::command]
fn db_prerestore(data_json: String) -> Result<(), String> {
    let path = data_file()?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dir = path.parent().ok_or("مسار البيانات غير متوفر")?;
    write_atomic(&dir.join(format!("before-restore-{secs}.json")), data_json.as_bytes())
}

/// No license server in HTML2App builds: the app runs without a license lock.
#[tauri::command]
fn license_status() -> Option<serde_json::Value> {
    None
}

#[tauri::command]
fn license_activate(_key: String) -> serde_json::Value {
    serde_json::json!({ "ok": false, "message": "التفعيل غير متوفر في هذه النسخة" })
}

#[tauri::command]
fn printers_list() -> serde_json::Value {
    serde_json::json!({ "printers": [], "default_printer": null, "engine": "none" })
}

#[tauri::command]
fn print_receipt(_job: serde_json::Value) -> Result<(), String> {
    Err("الطباعة المباشرة غير متوفرة هنا، ستفتح نافذة الطباعة العادية".into())
}

#[tauri::command]
fn print_labels(_job: serde_json::Value) -> Result<(), String> {
    Err("الطباعة المباشرة غير متوفرة هنا، ستفتح نافذة الطباعة العادية".into())
}

fn downloads_dir() -> Option<PathBuf> {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")?
    } else {
        std::env::var_os("HOME")?
    };
    Some(PathBuf::from(home).join("Downloads"))
}

fn data_dir(id: &str) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("HTML2App")
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".local/share/html2app")
    };
    Some(base.join(id))
}

fn plain(status: u16, text: &str) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(Cow::Owned(text.as_bytes().to_vec()))
        .expect("valid response")
}

fn handle(app: &Mutex<PackedApp>, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let data;
    let name;
    {
        let mut guard = app.lock().unwrap_or_else(|p| p.into_inner());
        name = match guard.lookup(req.uri().path()) {
            Some(n) => n,
            None => return plain(404, "404 - الملف غير موجود"),
        };
        data = match guard.read(&name) {
            Some(d) => d,
            None => return plain(500, "تعذّر قراءة الملف"),
        };
    }
    let mime = mime_for(&name);
    let total = data.len();

    let range = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .and_then(|r| parse_range(r, total));

    match range {
        Some((start, end)) => Response::builder()
            .status(206)
            .header("Content-Type", mime)
            .header("Accept-Ranges", "bytes")
            .header("Content-Range", format!("bytes {start}-{end}/{total}"))
            .body(Cow::Owned(data[start..=end].to_vec()))
            .expect("valid response"),
        None => Response::builder()
            .status(200)
            .header("Content-Type", mime)
            .header("Accept-Ranges", "bytes")
            .body(Cow::Owned(data))
            .expect("valid response"),
    }
}

/// Parse `bytes=a-b`, `bytes=a-` or `bytes=-n` into an inclusive range.
fn parse_range(header: &str, total: usize) -> Option<(usize, usize)> {
    if total == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;
    let spec = spec.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: usize = b.parse().ok()?;
        (total.saturating_sub(n), total - 1)
    } else {
        let start: usize = a.parse().ok()?;
        let end = if b.is_empty() { total - 1 } else { b.parse::<usize>().ok()?.min(total - 1) };
        (start, end)
    };
    if start > end || start >= total {
        return None;
    }
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=0-5000", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=2000-", 1000), None);
        assert_eq!(parse_range("items=1-2", 1000), None);
        assert_eq!(parse_range("bytes=5-2", 1000), None);
    }
}
