use std::cmp::Reverse;

fn folded(text: &str) -> String {
    let lower = text.to_lowercase();
    // Lowercasing may emit a word-final sigma in the path but not the query.
    if lower.contains('ς') {
        lower.replace('ς', "σ")
    } else {
        lower
    }
}

pub fn needle(query: &str) -> String {
    folded(&query.trim().replace('\\', "/"))
}

/// Build the cached sort key for a case-insensitive quick-open match.
pub fn key(relative_path: &str, needle: &str) -> Option<(Reverse<u8>, usize, String)> {
    if needle.is_empty() {
        return None;
    }
    let mut path = folded(relative_path);
    if path.contains('\\') {
        path = path.replace('\\', "/");
    }
    if !path.contains(needle) {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(&path);
    let score = if name == needle {
        4
    } else if name.starts_with(needle) {
        3
    } else if name.contains(needle) {
        2
    } else {
        1
    };
    Some((Reverse(score), relative_path.encode_utf16().count(), path))
}

#[cfg(test)]
mod tests {
    fn key(path: &str, query: &str) -> Option<(std::cmp::Reverse<u8>, usize, String)> {
        super::key(path, &super::needle(query))
    }

    #[test]
    fn ranks_centauri_name_matches_before_folder_matches() {
        let exact = key("src/Centauri", "centauri").unwrap();
        let prefix = key("src/CentauriPanel.rs", "centauri").unwrap();
        let infix = key("src/MyCentauri.rs", "centauri").unwrap();
        let folder = key("Centauri/src/main.rs", "centauri").unwrap();
        assert!(exact.0 < prefix.0 && prefix.0 < infix.0 && infix.0 < folder.0);
    }

    #[test]
    fn handles_case_spaces_and_utf16_length() {
        assert!(key("a/FILE name.rs", " file NAME ").is_some());
        assert_eq!(key("a/é.rs", "é").unwrap().1, 6);
        assert!(key("x/other.rs", "  ").is_none());
        assert!(key("x/other.rs", "absent").is_none());
    }

    #[test]
    fn normalizes_windows_paths_and_unicode_case() {
        let k = key(r"SRC\ПАПКА\Файл.rs", "файл").unwrap();
        assert_eq!(k.0.0, 3);
        assert_eq!(k.2, "src/папка/файл.rs");
        assert!(key(r"SRC\ПАПКА\Файл.rs", "папка").is_some());
    }
}

#[test]
fn quick_open_matches_final_and_medial_sigma() {
    for s in ["Σ", "σ", "ς"] {
        assert!(key("ΟΣ.txt", &needle(s)).is_some());
        assert!(key("ΣΟΣ.txt", &needle(s)).is_some());
    }
}
