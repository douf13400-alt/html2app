/// Does this HTML refer to local files (images, css, js, other pages)?
/// Used to pre-tick the "include the folder" option for beginners.
pub fn needs_local_files(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    // `to_ascii_lowercase` keeps byte offsets identical to the original string.
    let bytes = lower.as_bytes();
    for key in ["src=", "href=", "poster=", "url("] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(key) {
            let start = from + pos + key.len();
            from = start;
            // `src=` must not be the tail of another word like `data-src=` ... that is fine too.
            if let Some(value) = read_value(&html[start..], bytes.get(start).copied()) {
                if is_local_ref(&value) {
                    return true;
                }
            }
        }
    }
    false
}

fn read_value(rest: &str, first: Option<u8>) -> Option<String> {
    let rest = rest.trim_start();
    let first = rest.as_bytes().first().copied().or(first)?;
    if first == b'"' || first == b'\'' {
        let inner = &rest[1..];
        let end = inner.find(first as char)?;
        Some(inner[..end].trim().to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == ')')
            .unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

fn is_local_ref(v: &str) -> bool {
    if v.is_empty() || v.len() > 300 {
        return false;
    }
    let l = v.to_ascii_lowercase();
    const REMOTE: [&str; 11] = [
        "#", "http:", "https:", "//", "data:", "mailto:", "tel:", "javascript:", "blob:", "about:", "ws:",
    ];
    if REMOTE.iter().any(|p| l.starts_with(p)) {
        return false;
    }
    // template placeholders / JS expressions are not file names
    if l.contains("${") || l.contains("{{") || l.contains('+') || l.contains('(') || l.contains(' ') && !l.contains('.') {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_local_refs() {
        assert!(needs_local_files(r#"<img src="img/logo.png">"#));
        assert!(needs_local_files(r#"<link rel=stylesheet href=style.css>"#));
        assert!(needs_local_files("<div style=\"background:url('bg.jpg')\">"));
        assert!(needs_local_files(r#"<a href="page2.html">x</a>"#));
    }

    #[test]
    fn ignores_remote_refs() {
        assert!(!needs_local_files(r#"<script src="https://cdn.x.com/a.js"></script>"#));
        assert!(!needs_local_files(r##"<a href="#top">x</a><a href="mailto:a@b.c">m</a>"##));
        assert!(!needs_local_files(r#"<img src="data:image/png;base64,AAAA">"#));
        assert!(!needs_local_files(r#"<link href="//fonts.googleapis.com/css">"#));
        assert!(!needs_local_files("<p>nothing here</p>"));
    }
}
