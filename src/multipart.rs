//! Reads what the Shortcut sends: a form with a text and a file. The upload is a file mapped into
//! memory, so a long video is never copied into it.

use std::collections::HashMap;
use std::ops::Range;

use memchr::memmem;

pub struct Part {
    pub file_name: String,
    pub kind: String,
    pub data: Range<usize>,
}

/// The Shortcut sends two, each with a few short lines about it.
const MOST_PARTS: usize = 16;
const LONGEST_HEAD: usize = 8 << 10;

/// {field: part}
pub fn parse(body: &[u8], boundary: &str) -> Result<HashMap<String, Part>, String> {
    let line = [b"--", boundary.as_bytes()].concat();
    let end_line = [b"\r\n", &line[..]].concat();
    let end_finder = memmem::Finder::new(&end_line);
    let mut parts = HashMap::new();
    let mut at = memmem::find(body, &line);
    let mut count = 0;
    while let Some(position) = at {
        let start = position + line.len();
        if body.get(start..start + 2) != Some(b"\r\n") {
            break;
        }
        count += 1;
        if count > MOST_PARTS {
            return Err("the upload has too many parts".into());
        }
        let end = start + end_finder.find(&body[start..]).ok_or("the upload was cut off")?;
        if let Some(split) = memmem::find(&body[start..end.min(start + LONGEST_HEAD)], b"\r\n\r\n") {
            let (mut field, mut file_name, mut kind) = (String::new(), String::new(), String::new());
            for header in String::from_utf8_lossy(&body[start..start + split]).split("\r\n") {
                let (name, value) = header.split_once(':').unwrap_or((header, ""));
                if name.trim().eq_ignore_ascii_case("content-disposition") {
                    field = parameter(value, "name").unwrap_or_default();
                    file_name = parameter(value, "filename").unwrap_or_default();
                } else if name.trim().eq_ignore_ascii_case("content-type") {
                    kind = essence(value);
                }
            }
            parts.insert(field, Part { file_name, kind, data: start + split + 4..end });
        }
        at = Some(end + 2);
    }
    Ok(parts)
}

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

    #[test]
    fn data_may_look_like_a_boundary() {
        let data = b"%PDF\r\n--Boun\r\n\r\n\x00\xff";
        let body = [b"--Bound\r\nContent-Disposition: form-data; name=\"file\"; filename=\"d.pdf\"\r\nContent-Type: Application/PDF\r\n\r\n", &data[..], b"\r\n--Bound--\r\n"].concat();
        let parts = parse(&body, "Bound").unwrap();
        assert_eq!(&body[parts["file"].data.clone()], data);
        assert_eq!((parts["file"].file_name.as_str(), parts["file"].kind.as_str()), ("d.pdf", "application/pdf"));
        assert!(parse(&body[..body.len() - 12], "Bound").is_err(), "cut off");
        assert!(parse(b"", "Bound").unwrap().is_empty());
    }

    #[test]
    fn odd_forms_do_no_harm() {
        let bare = parse(b"--B\r\n\r\nhello\r\n--B--", "B").unwrap();
        assert_eq!(bare[""].data, 7..12);
        assert!(parse(&b"--B\r\nA: b\r\n\r\nx\r\n".repeat(17), "B").is_err());
        let long = [b"--B\r\n", &[0xff; LONGEST_HEAD][..], b"\r\n\r\nx\r\n--B--"].concat();
        assert!(parse(&long, "B").unwrap().is_empty());
    }
}
