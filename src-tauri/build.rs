use std::{env, fs, path::PathBuf};

fn main() {
    // Optional: `rcedit-x64.exe` placed next to this file gets embedded and is used to
    // change the icon of the generated .exe files. If it is missing, an empty file is embedded.
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("rcedit.exe");
    println!("cargo:rerun-if-changed=rcedit-x64.exe");
    if std::path::Path::new("rcedit-x64.exe").exists() {
        fs::copy("rcedit-x64.exe", &out).unwrap();
    } else {
        fs::write(&out, b"").unwrap();
    }
    tauri_build::build();
}
