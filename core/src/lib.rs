//! Core logic of HTML2App (no GUI, fully testable).
//!
//! A generated application is a copy of the HTML2App executable with a
//! payload appended at the end:
//!
//! ```text
//! [ original .exe bytes ][ manifest_len:u32 ][ manifest json ][ zip archive ][ payload_len:u64 ][ MAGIC:8 ]
//! ```

pub mod collect;
pub mod icon;
pub mod mime;
pub mod packed;
pub mod payload;
pub mod scan;

pub use collect::{collect_files, Collected, SourceFile};
pub use packed::PackedApp;
pub use payload::{append_payload, has_payload, Manifest};

/// FNV-1a 64-bit hash (stable across runs, used for ids).
pub fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Stable identifier for an app name: ascii slug + short hash.
/// Used for the per-app WebView data folder (so two apps never share storage).
pub fn make_id(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "app" } else { slug };
    let slug: String = slug.chars().take(40).collect();
    format!("{}-{:08x}", slug, fnv1a(name) as u32)
}

/// A file name that is safe on Windows (no forbidden characters, no trailing dots/spaces).
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim().to_string();
    if cleaned.is_empty() {
        "app".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_distinct() {
        assert_eq!(make_id("Carte Visite"), make_id("Carte Visite"));
        assert_ne!(make_id("بطاقة"), make_id("تطبيق"));
        assert!(make_id("Carte Visite").starts_with("carte-visite-"));
        assert!(make_id("بطاقة").starts_with("app-"));
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(safe_file_name("a:b/c*d?"), "a_b_c_d_");
        assert_eq!(safe_file_name("  ..  "), "app");
        assert_eq!(safe_file_name("Carte Visite"), "Carte Visite");
    }
}
