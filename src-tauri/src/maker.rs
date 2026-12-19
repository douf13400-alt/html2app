//! The maker window: choose an HTML file, a name, press a button, get an .exe.

use base64::Engine;
use html2app_core::{
    append_payload, collect_files, icon, make_id, safe_file_name, scan::needs_local_files, Manifest,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;

/// rcedit.exe (embedded at build time when `src-tauri/rcedit-x64.exe` exists), used to set the exe icon.
#[cfg(windows)]
static RCEDIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rcedit.exe"));

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PickedHtml {
    path: String,
    file_name: String,
    folder: String,
    suggested_name: String,
    needs_folder: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PickedIcon {
    path: String,
    data_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildRequest {
    html_path: String,
    name: String,
    icon_path: Option<String>,
    include_folder: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildResult {
    path: String,
    size: u64,
    warning: Option<String>,
}

#[derive(Serialize, Clone)]
struct Progress {
    pct: u32,
    text: String,
}

fn describe_html(path: &Path) -> Result<PickedHtml, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext != "html" && ext != "htm" {
        return Err("اختر ملفًا بامتداد .html أو .htm".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("تعذّر قراءة الملف: {e}"))?;
    let head = &bytes[..bytes.len().min(5_000_000)];
    let text = String::from_utf8_lossy(head);
    Ok(PickedHtml {
        path: path.to_string_lossy().to_string(),
        file_name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        folder: path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        suggested_name: path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        needs_folder: needs_local_files(&text),
    })
}

#[tauri::command]
async fn pick_html(app: AppHandle) -> Result<Option<PickedHtml>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title("اختر ملف HTML")
        .add_filter("HTML", &["html", "htm"])
        .blocking_pick_file();
    match picked {
        Some(fp) => {
            let path = fp.into_path().map_err(|e| e.to_string())?;
            describe_html(&path).map(Some)
        }
        None => Ok(None),
    }
}

/// Used by drag & drop.
#[tauri::command]
fn describe_dropped(path: String) -> Result<PickedHtml, String> {
    describe_html(Path::new(&path))
}

#[tauri::command]
async fn pick_icon(app: AppHandle) -> Result<Option<PickedIcon>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title("اختر صورة للأيقونة")
        .add_filter("Images", &["png", "jpg", "jpeg"])
        .blocking_pick_file();
    let Some(fp) = picked else { return Ok(None) };
    let path = fp.into_path().map_err(|e| e.to_string())?;
    let bytes = fs::read(&path).map_err(|e| format!("تعذّر قراءة الصورة: {e}"))?;
    let png = icon::normalize_icon(&bytes)?;
    let data_url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
    Ok(Some(PickedIcon { path: path.to_string_lossy().to_string(), data_url }))
}

fn emit(app: &AppHandle, pct: u32, text: &str) {
    let _ = app.emit("progress", Progress { pct, text: text.to_string() });
}

#[tauri::command]
async fn build_app(app: AppHandle, req: BuildRequest) -> Result<Option<BuildResult>, String> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err("اكتب اسم التطبيق.".into());
    }
    let html = PathBuf::from(&req.html_path);
    if !html.is_file() {
        return Err("ملف HTML غير موجود، اختره من جديد.".into());
    }

    let mut out = match app
        .dialog()
        .file()
        .set_title("أين تريد حفظ التطبيق؟")
        .set_file_name(format!("{}.exe", safe_file_name(&name)))
        .add_filter("Application", &["exe"])
        .blocking_save_file()
    {
        Some(fp) => fp.into_path().map_err(|e| e.to_string())?,
        None => return Ok(None),
    };
    if cfg!(windows) && out.extension().map(|e| !e.eq_ignore_ascii_case("exe")).unwrap_or(true) {
        out.as_mut_os_string().push(".exe");
    }

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = do_build(&handle, &req, &name, &html, &out);
        if result.is_err() {
            let _ = fs::remove_file(&out);
        }
        result.map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn do_build(app: &AppHandle, req: &BuildRequest, name: &str, html: &Path, out: &Path) -> Result<BuildResult, String> {
    emit(app, 3, "جارٍ فحص الملفات…");
    let collected = collect_files(html, req.include_folder, &[out.to_path_buf()])?;

    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if let (Ok(a), Ok(b)) = (fs::canonicalize(&me), fs::canonicalize(out)) {
        if a == b {
            return Err("لا يمكن الحفظ فوق برنامج HTML2App نفسه. اختر اسمًا أو مكانًا آخر.".into());
        }
    }

    emit(app, 12, "جارٍ نسخ البرنامج…");
    fs::copy(&me, out).map_err(|e| format!("تعذّر إنشاء الملف (جرّب مجلدًا آخر): {e}"))?;

    emit(app, 25, "جارٍ تجهيز الأيقونة…");
    let icon_png = match req.icon_path.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => {
            let bytes = fs::read(p).map_err(|e| format!("تعذّر قراءة الأيقونة: {e}"))?;
            icon::normalize_icon(&bytes)?
        }
        None => icon::default_icon(name)?,
    };
    let mut warning = None;
    if let Err(w) = patch_exe_icon(out, &icon_png, name) {
        warning = Some(w);
    }

    emit(app, 40, "جارٍ تحزيم ملفاتك…");
    let manifest = Manifest { name: name.to_string(), id: make_id(name), entry: collected.entry.clone(), has_icon: true };
    let mut last_pct = 0u32;
    append_payload(out, &manifest, &collected.files, Some(&icon_png), &mut |done, total| {
        let pct = 40 + (done * 55 / total.max(1)) as u32;
        if pct != last_pct {
            last_pct = pct;
            emit(app, pct, "جارٍ تحزيم ملفاتك…");
        }
    })?;

    let size = fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    emit(app, 100, "تم! التطبيق جاهز.");
    Ok(BuildResult { path: out.to_string_lossy().to_string(), size, warning })
}

/// Change the icon / description shown by Windows for the generated .exe.
#[cfg(windows)]
fn patch_exe_icon(exe: &Path, icon_png: &[u8], name: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const NOTE: &str = "أيقونة ملف exe في المستكشف لم تتغيّر، لكن أيقونتك تظهر في النافذة وشريط المهام.";
    if RCEDIT.is_empty() {
        return Err(NOTE.into());
    }
    let ico = icon::to_ico(icon_png)?;
    let dir = std::env::temp_dir().join(format!("html2app-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|_| NOTE.to_string())?;
    let tool = dir.join("rcedit.exe");
    let ico_path = dir.join("icon.ico");
    let run = || -> Result<(), String> {
        fs::write(&tool, RCEDIT).map_err(|e| e.to_string())?;
        fs::write(&ico_path, &ico).map_err(|e| e.to_string())?;
        let status = std::process::Command::new(&tool)
            .arg(exe)
            .arg("--set-icon")
            .arg(&ico_path)
            .args(["--set-version-string", "ProductName", name])
            .args(["--set-version-string", "FileDescription", name])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| e.to_string())?;
        if status.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&status.stderr).trim().to_string())
        }
    };
    let r = run();
    let _ = fs::remove_dir_all(&dir);
    r.map_err(|_| NOTE.to_string())
}

#[cfg(not(windows))]
fn patch_exe_icon(_exe: &Path, _icon_png: &[u8], _name: &str) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
fn reveal(path: String) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
    }
    #[cfg(not(windows))]
    {
        if let Some(parent) = Path::new(&path).parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

#[tauri::command]
fn launch(path: String) -> Result<(), String> {
    std::process::Command::new(&path).spawn().map(|_| ()).map_err(|e| format!("تعذّر تشغيل التطبيق: {e}"))
}

pub fn run(context: tauri::Context) {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![pick_html, describe_dropped, pick_icon, build_app, reveal, launch])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("HTML2App")
                .inner_size(680.0, 800.0)
                .min_inner_size(520.0, 640.0)
                .center()
                .build()?;
            Ok(())
        })
        .run(context);
    if let Err(e) = result {
        eprintln!("{e}");
    }
}
