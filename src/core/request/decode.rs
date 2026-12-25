use encoding_rs::Encoding;
use once_cell::sync::Lazy;
use regex::bytes::Regex;

const META_SCAN_SIZE: usize = 8 * 1024;

static HEADER_CHARSET_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(?i-u)charset\s*=\s*["']?([\w-]+)"#).unwrap());
static META_CHARSET_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new(r#"(?i-u)<meta\s[^>]*charset\s*=\s*["']?\s*([\w-]+)"#).unwrap());

pub fn decode_body(body: &[u8], content_type: Option<&str>) -> Option<String> {
    let head = &body[..body.len().min(META_SCAN_SIZE)];
    let encoding = content_type
        .and_then(|x| find_encoding(&HEADER_CHARSET_REGEX, x.as_bytes()))
        .or_else(|| find_encoding(&META_CHARSET_REGEX, head).map(Encoding::output_encoding));

    match encoding {
        Some(encoding) => Some(encoding.decode(body).0.into_owned()),
        None => String::from_utf8(body.to_vec())
            .inspect_err(|e| tracing::error!("Failed to convert response body to UTF-8 string: {}", e))
            .ok(),
    }
}

fn find_encoding(regex: &Regex, content: &[u8]) -> Option<&'static Encoding> {
    Encoding::for_label(&regex.captures(content)?[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{EUC_JP, ISO_2022_JP, SHIFT_JIS};

    #[test]
    fn charset_in_header_is_used() {
        for (encoding, content_type) in [
            (SHIFT_JIS, "text/html; charset=Shift_JIS"),
            (EUC_JP, "text/html;charset=\"euc-jp\""),
            (ISO_2022_JP, "text/html; Charset=ISO-2022-JP"),
        ] {
            let body = encoding.encode("<title>日本語</title>").0;
            assert_eq!(decode_body(&body, Some(content_type)).as_deref(), Some("<title>日本語</title>"));
        }
    }

    #[test]
    fn charset_in_meta_is_used() {
        for meta in [
            r#"<meta charset="Shift_JIS">"#,
            r#"<META http-equiv="Content-Type" content="text/html; charset=x-sjis">"#,
        ] {
            let html = format!("<title>日本語</title>{meta}");
            let body = SHIFT_JIS.encode(&html).0;
            assert_eq!(decode_body(&body, Some("text/html")), Some(html));
        }
    }

    #[test]
    fn header_takes_precedence_over_meta() {
        let html = r#"<meta charset="Shift_JIS">日本語"#;
        assert_eq!(decode_body(html.as_bytes(), Some("text/html; charset=utf-8")).as_deref(), Some(html));
    }

    #[test]
    fn undeclared_body_is_treated_as_utf8() {
        assert_eq!(decode_body("日本語".as_bytes(), None).as_deref(), Some("日本語"));
        assert_eq!(decode_body(&SHIFT_JIS.encode("日本語").0, None), None);
    }
}
