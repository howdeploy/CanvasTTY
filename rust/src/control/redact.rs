use std::sync::{Mutex, OnceLock, Weak};
use zeroize::Zeroizing;

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) type Mask = std::sync::Arc<Zeroizing<String>>;
type Registered = Mutex<Vec<Weak<Zeroizing<String>>>>;
static PLUGIN_VALUES: OnceLock<Registered> = OnceLock::new();

// Weak registrations disappear when the owning service or plugin stops.
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(crate) fn register(value: &str) -> Option<Mask> {
    use std::sync::Arc;
    if !(8..=4096).contains(&value.encode_utf16().count()) {
        return None;
    }
    let mut registered = PLUGIN_VALUES.get_or_init(Default::default).lock().ok()?;
    registered.retain(|m| m.strong_count() > 0);
    if let Some(m) = registered
        .iter()
        .filter_map(Weak::upgrade)
        .find(|m| m.as_str() == value)
    {
        return Some(m);
    }
    if registered.len() >= 1024 {
        return None;
    }
    let value = Arc::new(Zeroizing::new(value.to_owned()));
    registered.push(Arc::downgrade(&value));
    Some(value)
}
pub(crate) fn masked_tail(screen: &str, limit: usize) -> String {
    let screen: String = screen
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let bytes = screen.as_bytes();
    let mut spans = Vec::<(usize, usize)>::new();
    let mut i = 0;

    while i < bytes.len() {
        if !is_word(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_word(bytes[i]) {
            i += 1;
        }
        let token = &screen[start..i];
        let github = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"]
            .iter()
            .any(|prefix| token.starts_with(prefix) && token.len() >= prefix.len() + 20);
        let openai = token.starts_with("sk-") && token.len() >= 24;
        if github || openai {
            spans.push((start, i));
        }
        let key = token.trim_start_matches('-').to_ascii_uppercase();
        if credential_name(&key) {
            let mut p = i;
            if start > 0
                && matches!(bytes[start - 1], b'"' | b'\'')
                && bytes.get(p) == Some(&bytes[start - 1])
            {
                p += 1;
            }
            while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let assignment = p < bytes.len() && matches!(bytes[p], b'=' | b':');
            if assignment || token.starts_with("--") && p > i {
                p += usize::from(assignment);
                while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                    p += 1;
                }
                let value_start = p;
                if key == "AUTHORIZATION"
                    && (starts_ascii_ci(&bytes[p..], b"Bearer ")
                        || starts_ascii_ci(&bytes[p..], b"Basic "))
                {
                    p += if bytes[p + 1].eq_ignore_ascii_case(&b'e') {
                        7
                    } else {
                        6
                    };
                    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                        p += 1;
                    }
                    while p < bytes.len() && !value_end(bytes[p]) {
                        p += 1;
                    }
                } else if p < bytes.len() && (bytes[p] == b'\'' || bytes[p] == b'\"') {
                    let quote = bytes[p];
                    p += 1;
                    let content = p;
                    while p < bytes.len() && bytes[p] != quote {
                        if bytes[p] == b'\\' && p + 1 < bytes.len() {
                            p += 1;
                        }
                        p += 1;
                    }
                    if p == content {
                        continue;
                    }
                    if p < bytes.len() {
                        p += 1;
                    }
                } else {
                    while p < bytes.len() && !value_end(bytes[p]) {
                        p += 1;
                    }
                }
                if p > value_start {
                    spans.push((value_start, p));
                    i = p;
                }
            }
        }
    }

    // PEM private-key blocks are sensitive as a whole, including their headers.
    let lower = screen.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("-----begin ") {
        let start = from + rel;
        let Some(head_end_rel) = lower[start + 11..]
            .find("-----")
            .map(|n| start + 11 + n + 5)
        else {
            break;
        };
        if lower[start..head_end_rel].contains("private key") {
            let end = lower[head_end_rel..]
                .find("-----end ")
                .and_then(|n| {
                    let marker = head_end_rel + n;
                    lower[marker + 9..]
                        .find("-----")
                        .map(|m| marker + 9 + m + 5)
                })
                .unwrap_or(bytes.len());
            spans.push((start, end));
            from = end.max(start + 1);
        } else {
            from = head_end_rel.max(start + 1);
        }
    }

    if let Some(registry) = PLUGIN_VALUES.get()
        && let Ok(mut values) = registry.lock()
    {
        values.retain(|v| {
            let Some(secret) = v.upgrade() else {
                return false;
            };
            spans.extend(
                screen
                    .match_indices(secret.as_str())
                    .map(|(i, word)| (i, i + word.len())),
            );
            true
        });
    }
    spans.sort_unstable();
    let mut redacted = String::with_capacity(screen.len());
    let mut at = 0;
    for (start, end) in spans {
        if start < at {
            at = at.max(end);
            continue;
        }
        redacted.push_str(&screen[at..start]);
        redacted.push_str("[REDACTED]");
        at = end;
    }
    redacted.push_str(&screen[at..]);
    let start = redacted
        .char_indices()
        .rev()
        .nth(limit)
        .map_or(0, |(idx, c)| idx + c.len_utf8());
    redacted[start..].to_owned()
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_-".contains(&b)
}
fn credential_name(key: &str) -> bool {
    matches!(
        key,
        "API_KEY"
            | "APIKEY"
            | "TOKEN"
            | "ACCESS_TOKEN"
            | "AUTH_TOKEN"
            | "REFRESH_TOKEN"
            | "PASSWORD"
            | "PASSWD"
            | "SECRET"
            | "CLIENT_SECRET"
            | "AUTHORIZATION"
    ) || key.ends_with("_API_KEY")
        || key.ends_with("_TOKEN")
        || key.ends_with("_PASSWORD")
        || key.ends_with("_SECRET")
}
fn value_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b',' || b == b';' || b == b'&'
}
fn starts_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

#[cfg(test)]
mod tests {
    use super::masked_tail;

    #[test]
    fn masks_assignments_and_preserves_ordinary_text() {
        let text = "export API_KEY=alpha123 TOKEN: \"beta456\" PASSWORD='gamma789'\nAuthorization: Bearer delta000\ntokens used; Привет 🌍";
        let out = masked_tail(text, 512);
        for secret in ["alpha123", "beta456", "gamma789", "delta000"] {
            assert!(!out.contains(secret), "{out}");
        }
        assert!(out.contains("tokens used"));
        assert!(out.contains("Привет 🌍"));
    }

    #[test]
    fn masks_known_tokens_private_keys_and_before_tail_clipping() {
        let gh = format!("ghp_{}", "a".repeat(36));
        let ai = format!("sk-{}", "b".repeat(30));
        let text = format!(
            "head API_KEY=topsecret\n{gh}\n{ai}\n-----BEGIN PRIVATE KEY-----\nprivate-material\n-----END PRIVATE KEY-----\ntail"
        );
        let out = masked_tail(&text, 24);
        assert!(!out.contains("topsecret"));
        assert!(!out.contains(&gh));
        assert!(!out.contains(&ai));
        assert!(!out.contains("private-material"));
        assert!(!out.contains("PRIVATE KEY"));
        assert!(out.ends_with("tail"));
    }

    #[test]
    fn quoted_keys_overlaps_and_escaped_values() {
        let text =
            r#"{"password":"value\"still-private"} --token secret123 Authorization: Basic abcdef"#;
        let cleaned = masked_tail(text, 1000);
        for secret in ["still-private", "secret123", "abcdef"] {
            assert!(!cleaned.contains(secret), "{cleaned}");
        }
        assert_eq!(masked_tail("API_KEY=long-fictional-fixture", 5), "CTED]");
        assert_eq!(
            masked_tail(
                "TOKEN=-----BEGIN PRIVATE KEY-----\nleak\n-----END PRIVATE KEY-----",
                512
            ),
            "TOKEN=[REDACTED]"
        );
    }

    #[test]
    fn clips_by_characters_and_strips_control_chars() {
        assert_eq!(masked_tail("a\x01Привет🌍\t!", 3), "🌍\t!");
    }
}
