use html5ever::{
    driver::{self, ParseOpts},
    tendril::TendrilSink,
};
use reqwest::StatusCode;
use scraper::{Html, HtmlTreeSink};
use std::{
    ops::Deref,
    time::{Duration, Instant},
};
use url::Url;

use crate::core::request;

const PARSE_CHUNK_SIZE: usize = 1024;
const PARSE_TIME_LIMIT: Duration = Duration::from_millis(500);

pub fn parse_html(html: &str) -> Html {
    let started_at = Instant::now();
    let mut parser = driver::parse_document(HtmlTreeSink::new(Html::new_document()), ParseOpts::default());
    let mut rest = html;

    while !rest.is_empty() {
        if started_at.elapsed() > PARSE_TIME_LIMIT {
            tracing::warn!(
                "HTML parsing was exceeded the time limit ({} of {} bytes were skipped)",
                rest.len(),
                html.len()
            );
            break;
        }

        let (chunk, remaining) = rest.split_at(rest.floor_char_boundary(PARSE_CHUNK_SIZE));
        parser.process(chunk.into());
        rest = remaining;
    }

    parser.finish()
}

pub fn select_attr(html: &Html, attr: &str, selectors: &[&(dyn Deref<Target = scraper::Selector> + Sync)]) -> Option<String> {
    for selector in selectors {
        if let Some(element) = html.select(selector).next() &&
            let Some(value) = element.value().attr(attr) &&
            !value.trim().is_empty()
        {
            return Some(value.to_string());
        }
    }

    None
}

pub fn select_text(html: &Html, selector: &scraper::Selector) -> Option<String> {
    html.select(selector).next().map(|element| element.text().collect())
}

pub fn text_clamp(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_string()
    } else {
        let mut result = String::new();
        for (i, c) in s.chars().enumerate() {
            if i >= max_len {
                break;
            }
            result.push(c);
        }
        result.push_str("...");
        result
    }
}

pub fn resolve_absolute_url(base: &Url, relative: &str) -> Option<String> {
    match base.join(relative) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => Some(url.to_string()),
        _ => None,
    }
}

pub async fn url_exists_check(url: &Option<Url>) -> bool {
    let Some(url) = url else {
        return false;
    };

    // 405: HEAD is not supported
    request::head(url.as_str())
        .await
        .is_ok_and(|status| status.is_success() || status == StatusCode::METHOD_NOT_ALLOWED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::summary::selector;

    #[test]
    fn chunked_parsing_matches_whole_document_parsing() {
        let html = format!(
            "<!doctype html><title>日本語&amp;タイトル</title>{}",
            "<div class='あ'>段落 &copy;<br></div>".repeat(1000)
        );
        assert_eq!(parse_html(&html).html(), Html::parse_document(&html).html());
    }

    #[test]
    fn empty_attributes_are_skipped() {
        let html = parse_html(r#"<meta property="og:title" content=" "><meta name="twitter:title" content="title">"#);
        let select = |selectors: &[&(dyn Deref<Target = scraper::Selector> + Sync)]| select_attr(&html, "content", selectors);

        assert_eq!(
            select(&[&selector::META_OG_TITLE_PROPERTY, &selector::META_TWITTER_TITLE_NAME]).as_deref(),
            Some("title")
        );
        assert_eq!(select(&[&selector::META_OG_TITLE_PROPERTY]), None);
    }

    #[test]
    fn only_http_urls_are_resolved() {
        let base = Url::parse("https://example.com/dir/page").unwrap();
        let resolve = |url| resolve_absolute_url(&base, url);

        assert_eq!(resolve("image.png").as_deref(), Some("https://example.com/dir/image.png"));
        assert_eq!(resolve("//cdn.example.com/a").as_deref(), Some("https://cdn.example.com/a"));
        assert_eq!(resolve("http://example.com/a").as_deref(), Some("http://example.com/a"));

        for url in ["javascript:alert(1)", " JaVa\nScript:alert(1)", "data:text/html,x", "file:///etc/passwd"] {
            assert_eq!(resolve(url), None);
        }
    }

    #[test]
    fn parsing_crafted_html_is_time_limited() {
        let nested = "<div>".repeat(400_000);
        let attributes = format!("<a {}>", (0..400_000).map(|i| format!("a{i} ")).collect::<String>());

        for crafted in [nested, attributes] {
            let started_at = Instant::now();
            let html = parse_html(&format!("<title>title</title>{crafted}"));
            assert!(started_at.elapsed() < Duration::from_secs(5));
            assert_eq!(select_text(&html, &selector::TITLE).as_deref(), Some("title"));
        }
    }
}
