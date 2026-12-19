//! Generates the icon set of HTML2App itself: `cargo run --example make_icons -- ../src-tauri/icons`
use image::{imageops, RgbaImage};
use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env::args().nth(1).unwrap_or_else(|| "icons".into()));
    fs::create_dir_all(&dir).unwrap();
    let png = html2app_core::icon::default_icon("HTML2App").unwrap();
    let base: RgbaImage = image::load_from_memory(&png).unwrap().to_rgba8();
    let save = |name: &str, size: u32| {
        let img = imageops::resize(&base, size, size, imageops::FilterType::Lanczos3);
        img.save(dir.join(name)).unwrap();
    };
    save("32x32.png", 32);
    save("128x128.png", 128);
    save("128x128@2x.png", 256);
    save("icon.png", 256);
    fs::write(dir.join("icon.ico"), html2app_core::icon::to_ico(&png).unwrap()).unwrap();
    println!("icons written to {}", dir.display());
}
