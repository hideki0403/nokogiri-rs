use crate::core::{
    request::{self, RequestOptions},
    summary::{
        def::{SummalyHandler, SummarizeArguments, SummaryResult, SummaryResultWithMetadata},
        utility::text_clamp,
    },
};
use async_trait::async_trait;
use serde::Deserialize;
use url::Url;

pub struct WikipediaHandler;

#[async_trait]
impl SummalyHandler for WikipediaHandler {
    fn id(&self) -> &str {
        "wikipedia"
    }

    fn test(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or("");
        host == "wikipedia.org" || host.ends_with(".wikipedia.org")
    }

    async fn summarize(&self, args: &SummarizeArguments) -> Option<SummaryResultWithMetadata> {
        let (lang, title) = parse_page_url(&args.url)?;

        let mut options: RequestOptions = args.into();
        options.accept_mime = Some("application/json".to_string());

        let response = request::get(
            format!("https://{lang}.wikipedia.org/api/rest_v1/page/summary/{}", title.replace('/', "%2F")).as_str(),
            &options,
        )
        .await;

        let response = match response {
            Ok(resp) => {
                if !resp.response.status().is_success() {
                    return None;
                }
                resp
            }
            Err(_) => return None,
        };

        let response = response.text().await;
        let page_content = serde_json::from_str::<WikipediaApiResponse>(response.as_ref()?).ok()?;
        let result = SummaryResult {
            title: text_clamp(&page_content.title, 100),
            description: Some(text_clamp(&page_content.extract, 300)),
            icon: Some("https://wikipedia.org/static/favicon/wikipedia.ico".to_string()),
            sitename: Some("Wikipedia".to_string()),
            thumbnail: Some(format!(
                "https://wikipedia.org/static/images/project-logos/{}wiki.png",
                lang.replace('-', "_")
            )),
            ..Default::default()
        };

        Some(SummaryResultWithMetadata {
            summary: result,
            cache_ttl: 604800,
        })
    }
}

fn parse_page_url(url: &Url) -> Option<(&str, &str)> {
    let subdomain = url.host_str()?.strip_suffix("wikipedia.org")?;
    let lang = subdomain.split('.').next().filter(|x| !x.is_empty()).unwrap_or("en");

    // "/wiki/{title}" or "/{language variant}/{title}" (e.g. "/zh-tw/{title}")
    let (prefix, title) = url.path().strip_prefix('/')?.split_once('/')?;
    let is_page = prefix == "wiki" || prefix.split('-').next() == Some(lang);

    is_page.then_some((lang, title))
}

#[derive(Debug, Deserialize)]
pub struct WikipediaApiResponse {
    pub title: String,
    pub extract: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_and_title_are_extracted_from_page_url() {
        for (url, expected) in [
            ("https://en.wikipedia.org/wiki/TCP/IP", Some(("en", "TCP/IP"))),
            ("https://en.m.wikipedia.org/wiki/Rust?a=b#History", Some(("en", "Rust"))),
            ("https://ja.wikipedia.org/wiki/日本", Some(("ja", "%E6%97%A5%E6%9C%AC"))),
            ("https://zh.wikipedia.org/zh-tw/Rust", Some(("zh", "Rust"))),
            ("https://zh-yue.wikipedia.org/wiki/Rust", Some(("zh-yue", "Rust"))),
            ("https://wikipedia.org/wiki/Rust", Some(("en", "Rust"))),
            ("https://en.wikipedia.org/w/index.php?title=Rust", None),
            ("https://en.wikipedia.org/", None),
        ] {
            assert_eq!(parse_page_url(&Url::parse(url).unwrap()), expected, "{url}");
        }
    }
}
