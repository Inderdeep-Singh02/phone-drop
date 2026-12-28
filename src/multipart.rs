//! What a form says about its parts. Reading the form itself is in incoming.rs.

/// "Text/Plain; charset=utf-8" is text/plain.
pub fn essence(kind: &str) -> String {
    kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// `name` from `form-data; name="file"; filename="a;b.jpg"`.
pub fn parameter(header: &str, name: &str) -> Option<String> {
    let mut rest = header.split_once(';')?.1;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let mut value = String::new();
        let mut letters = after.char_indices();
        let quoted = after.starts_with('"');
        if quoted {
            letters.next();
        }
        let mut end = after.len();
        while let Some((at, letter)) = letters.next() {
            match letter {
                '"' if quoted => {
                    end = at + 1;
                    break;
                }
                ';' if !quoted => {
                    end = at;
                    break;
                }
                // Only quotes and backslashes are escaped.
                '\\' if quoted && after[at + 1..].starts_with(['"', '\\']) => value.extend(letters.next().map(|(_, next)| next)),
                _ => value.push(letter),
            }
        }
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(if quoted { value } else { value.trim().to_string() });
        }
        rest = after[end..].split_once(';')?.1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_with_odd_letters() {
        let header = r#" form-data; name="file"; filename="a;b \"c\" हिंदी = 1.pdf""#;
        assert_eq!(parameter(header, "name").as_deref(), Some("file"));
        assert_eq!(parameter(header, "filename").as_deref(), Some(r#"a;b "c" हिंदी = 1.pdf"#));
        assert_eq!(parameter("multipart/form-data; boundary=abc; x=y", "boundary").as_deref(), Some("abc"));
        assert_eq!(parameter(" form-data; name=\"text\"", "filename"), None);
        assert_eq!(parameter("text/plain", "boundary"), None);
    }
}
