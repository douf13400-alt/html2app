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
