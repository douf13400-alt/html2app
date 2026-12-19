// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod maker;
mod viewer;

use html2app_core::PackedApp;

fn main() {
    let context = tauri::generate_context!();

    // If this executable carries an appended payload it IS a generated app: show it.
    // Otherwise it is the maker (the tool that creates apps).
    let packed = std::env::current_exe().ok().map(|exe| PackedApp::open(&exe));
    match packed {
        Some(Ok(Some(app))) => viewer::run(context, app),
        Some(Err(e)) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
        _ => maker::run(context),
    }
}
