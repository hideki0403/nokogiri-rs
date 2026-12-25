use crate::core::{
    cache,
    request::{self, RequestOptions},
};
use reqwest::StatusCode;
use url::Url;

const MAX_ROBOTS_TXT_SIZE: usize = 128 * 1024;

struct RobotsTxt {
    content: Option<String>,
    cached: bool,
    failed: bool,
    disallowed: bool,
}

impl RobotsTxt {
    fn failed(disallowed: bool) -> Self {
        Self {
            content: None,
            cached: false,
            failed: true,
            disallowed,
        }
    }

    fn success(content: String, cached: bool) -> Self {
        Self {
            content: Some(content),
            cached,
            failed: false,
            disallowed: false,
        }
    }
}

pub async fn is_allowed_scraping(url: &Url) -> bool {
    let domain = match url.host_str() {
        Some(d) => d,
        None => return false,
    };

    let result = fetch(domain, url).await;
    if result.failed || result.content.is_none() {
        if !result.disallowed {
            cache::set_robotstxt_cache(domain, "").await;
        }

        return !result.disallowed;
    }

    let content = result.content.unwrap();
    let txt = limit_size(&content);
    let parsed = texting_robots::Robot::new("SummalyBot", txt.as_bytes());

    if !result.cached {
        let x = if parsed.is_ok() { txt } else { "" };
        cache::set_robotstxt_cache(domain, x).await;
    }

    parsed.map_or(true, |robot| robot.allowed(url.path()))
}

fn limit_size(content: &str) -> &str {
    if content.len() <= MAX_ROBOTS_TXT_SIZE {
        return content;
    }

    let head = &content[..content.floor_char_boundary(MAX_ROBOTS_TXT_SIZE)];
    &head[..head.rfind(['\n', '\r']).unwrap_or(0)]
}

async fn fetch(domain: &str, url: &Url) -> RobotsTxt {
    if let Some(cached) = cache::get_robotstxt_cache(domain).await {
        tracing::debug!("Robots.txt cache hit for domain: {}", domain);
        return RobotsTxt::success(cached, true);
    }

    let robots_url = match url.join("/robots.txt") {
        Ok(u) => u,
        Err(e) => {
            tracing::debug!("Failed to construct robots.txt URL for '{}': {}", url, e);
            return RobotsTxt::failed(false);
        }
    };

    let response = match request::get(robots_url.as_str(), &RequestOptions::default()).await {
        Ok(resp) => resp,
        Err(e) => {
            tracing::debug!("Failed to fetch robots.txt from '{}': {}", robots_url, e);
            return RobotsTxt::failed(false);
        }
    };

    let status = response.response.status();
    if !status.is_success() {
        tracing::debug!("Non-success status code for robots.txt from '{}': {}", robots_url, status);
        return RobotsTxt::failed(status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS);
    }

    if response.content_type().is_none_or(|x| !x.starts_with("text/plain")) {
        tracing::debug!("Invalid content type for robots.txt from '{}'", robots_url);
        return RobotsTxt::failed(false);
    }

    let content = match response.text().await {
        Some(x) => x,
        None => {
            tracing::debug!("Failed to read robots.txt content from '{}'", robots_url);
            return RobotsTxt::failed(false);
        }
    };

    RobotsTxt::success(content, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_robots_txt_is_kept() {
        let content = "User-agent: *\nDisallow: /private";
        assert_eq!(limit_size(content), content);
    }

    #[test]
    fn large_robots_txt_is_cut_at_line_break() {
        let line = "Disallow: /private";
        let limited = limit_size(&format!("{line}\n").repeat(MAX_ROBOTS_TXT_SIZE)).to_string();
        assert!(limited.len() <= MAX_ROBOTS_TXT_SIZE);
        assert!(limited.lines().all(|x| x == line));
    }

    #[test]
    fn large_robots_txt_can_be_cut_inside_multibyte_char() {
        assert_eq!(limit_size(&"あ".repeat(MAX_ROBOTS_TXT_SIZE)), "");
    }
}
