use crate::core::{
    request::{self, RequestOptions},
    summary::def::{SummalyHandler, SummarizeArguments, SummaryResult, SummaryResultWithMetadata},
};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::{
    StatusCode,
    header::{HeaderMap, HeaderValue, ORIGIN},
};
use serde::Deserialize;
use std::f64::consts::PI;
use url::Url;

static URL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^https?:\/\/((www|mobile)\.)?(twitter|x)\.com\/\w+\/status\/(?<id>\d+)([\/?#].*)?$").unwrap());

const FEATURES: &str = "tfw_timeline_list:;\
    tfw_follower_count_sunset:true;\
    tfw_tweet_edit_backend:on;\
    tfw_refsrc_session:on;\
    tfw_fosnr_soft_interventions_enabled:on;\
    tfw_show_birdwatch_pivots_enabled:on;\
    tfw_show_business_verified_badge:on;\
    tfw_duplicate_scribes_to_settings:on;\
    tfw_use_profile_image_shape_enabled:on;\
    tfw_show_blue_verified_badge:on;\
    tfw_legacy_timeline_sunset:true;\
    tfw_show_gov_verified_badge:on;\
    tfw_show_business_affiliate_badge:on;\
    tfw_tweet_edit_frontend:on";

pub struct TwitterHandler;

#[async_trait]
impl SummalyHandler for TwitterHandler {
    fn id(&self) -> &str {
        "twitter"
    }

    fn test(&self, url: &Url) -> bool {
        URL_REGEX.is_match(url.as_str())
    }

    async fn summarize(&self, args: &SummarizeArguments) -> Option<SummaryResultWithMetadata> {
        let url = &args.url;
        let id = URL_REGEX.captures(url.as_str())?.name("id")?.as_str();
        let mut options: RequestOptions = args.into();
        options.headers = Some(HeaderMap::from_iter([(ORIGIN, HeaderValue::from_static("https://platform.twitter.com"))]));

        let response = request::get(build_api_url(id)?.as_str(), &options).await.ok()?;
        let status = response.response.status();
        let tweet = parse_tweet(id, status, &response.text().await?)?;

        let is_twitter = url.domain().unwrap_or("").to_lowercase().contains("twitter");
        let data_available = match &tweet.__typename {
            Some(t) => t == "Tweet",
            None => false,
        };

        let mut result = SummaryResult {
            icon: if is_twitter {
                Some("https://abs.twimg.com/favicons/twitter.2.ico".to_string())
            } else {
                Some("https://x.com/favicon.ico".to_string())
            },
            sitename: if is_twitter {
                Some("Twitter".to_string())
            } else {
                Some("X".to_string())
            },
            sensitive: tweet.possibly_sensitive,
            ..Default::default()
        };

        if data_available {
            let Some(user) = &tweet.user else {
                tracing::info!("Tweet user data is missing for id: {}", id);
                return None;
            };

            let (Some(username), Some(screen_name)) = (&user.name, &user.screen_name) else {
                tracing::info!("Tweet user name or screen_name is missing for id: {}", id);
                return None;
            };

            let mut tweet_text = tweet.text.clone().unwrap_or_default();

            if let Some(entities) = &tweet.entities {
                entities.urls.iter().flatten().for_each(|x| {
                    if let (Some(url), Some(display_url)) = (&x.url, &x.display_url) {
                        tweet_text = tweet_text.replace(url, display_url);
                    }
                });

                entities.media.iter().flatten().for_each(|m| {
                    if let Some(url) = &m.url {
                        tweet_text = tweet_text.replace(url, "");
                    }
                });
            }

            let thumbnail = tweet
                .video
                .as_ref()
                .and_then(|v| v.poster.clone())
                .or_else(|| tweet.photos.as_ref().and_then(|p| p.first()).and_then(|p| p.url.clone()))
                .or_else(|| user.profile_image_url_https.clone().map(|url| url.replace("_normal.", ".")));

            result.title = format!("{username} (@{screen_name})");
            result.description = Some(tweet_text.trim().to_string());
            result.thumbnail = thumbnail;
        } else {
            result.title = if is_twitter { "Twitter".to_string() } else { "X".to_string() };
        }

        Some(SummaryResultWithMetadata {
            summary: result,
            cache_ttl: 3600,
        })
    }
}

fn build_api_url(id: &str) -> Option<Url> {
    let numeric_id = id.parse().ok()?;
    let mut url = Url::parse("https://cdn.syndication.twimg.com/tweet-result").ok()?;
    url.query_pairs_mut()
        .append_pair("id", id)
        .append_pair("lang", "en")
        .append_pair("features", FEATURES)
        .append_pair("token", &to_base36(numeric_id / 1e15 * PI).replace(['0', '.'], ""))
        .extend_pairs(signature_params(id, numeric_id));
    Some(url)
}

fn parse_tweet(id: &str, status: StatusCode, body: &str) -> Option<TweetData> {
    if status == StatusCode::NOT_FOUND {
        tracing::info!("Tweet not found (id: {}, status: {})", id, status);
        return None;
    }
    if !status.is_success() {
        tracing::error!("Failed to fetch tweet (id: {}, status: {})", id, status);
        return None;
    }
    serde_json::from_str(body).ok()
}

fn signature_params(id: &str, numeric_id: f64) -> Vec<(String, String)> {
    let mut rng = Mulberry32::from_id(id);
    let mut params = Vec::new();

    while rng.next_between(4.0, 10.0) > params.len() as f64 {
        let name = to_base36(rng.next_unit()).chars().skip(2).take(6).collect();
        let scaled_id = to_js_string(numeric_id * rng.next_byte());
        let tail_length = rng.next_between(7.0, 15.0) as usize;
        params.push((name, signature_value(&scaled_id, tail_length)));
    }

    params
}

fn signature_value(scaled_id: &str, tail_length: usize) -> String {
    let tail = &scaled_id[scaled_id.len().saturating_sub(tail_length)..];
    let mantissa = tail.split_once('e').map_or(tail, |(mantissa, _)| mantissa);
    let reversed: String = mantissa.chars().rev().filter(|c| *c != '0').collect();
    to_base36(reversed.parse().unwrap_or(0.0) * PI).replacen('.', "8", 1)
}

struct Mulberry32(u32);

impl Mulberry32 {
    fn from_id(id: &str) -> Self {
        let hash = id.bytes().fold(9, |hash: u32, byte| (hash ^ u32::from(byte)).wrapping_mul(9u32.pow(9)));
        Self(hash ^ (hash >> 9))
    }

    fn next_unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let a = (self.0 ^ (self.0 >> 15)).wrapping_mul(self.0 | 1);
        let b = a ^ a.wrapping_add((a ^ (a >> 7)).wrapping_mul(a | 61));
        f64::from(b ^ (b >> 14)) / 2f64.powi(32)
    }

    fn next_byte(&mut self) -> f64 {
        (self.next_unit() * 256.0).floor()
    }

    fn next_between(&mut self, min: f64, max: f64) -> f64 {
        let value = self.next_byte() * (max - min) / 255.0 + min;
        (value * 100.0).round() / 100.0
    }
}

fn to_js_string(value: f64) -> String {
    if value < 1e21 {
        value.to_string()
    } else {
        format!("{value:e}").replace('e', "e+")
    }
}

fn to_base36(value: f64) -> String {
    let mut digits = value as u64;
    let mut decimal_places = 0;
    let mut rest = value.fract();
    let mut tolerance = ((value.next_up() - value) / 2.0).max(f64::MIN_POSITIVE);

    while rest >= tolerance {
        rest *= 36.0;
        tolerance *= 36.0;
        digits = digits * 36 + rest as u64;
        decimal_places += 1;
        rest = rest.fract();

        let rounds_up = rest > 0.5 || (rest == 0.5 && digits % 2 == 1);
        if rounds_up && rest + tolerance > 1.0 {
            digits += 1;
            break;
        }
    }
    while decimal_places > 0 && digits.is_multiple_of(36) {
        digits /= 36;
        decimal_places -= 1;
    }

    let mut reversed = String::new();
    for position in 0.. {
        if position > 0 && position == decimal_places {
            reversed.push('.');
        }
        reversed.extend(char::from_digit((digits % 36) as u32, 36));
        digits /= 36;
        if digits == 0 && position >= decimal_places {
            break;
        }
    }
    reversed.chars().rev().collect()
}

#[derive(Debug, Deserialize)]
pub struct TweetData {
    pub __typename: Option<String>,
    pub text: Option<String>,
    pub user: Option<TweetUser>,
    pub entities: Option<TweetEntities>,
    pub photos: Option<Vec<TweetPhoto>>,
    pub video: Option<TweetVideo>,
    pub possibly_sensitive: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct TweetUser {
    pub name: Option<String>,
    pub screen_name: Option<String>,
    pub profile_image_url_https: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TweetEntities {
    pub urls: Option<Vec<TwitterUrl>>,
    pub media: Option<Vec<TwitterUrl>>,
}

#[derive(Debug, Deserialize)]
pub struct TwitterUrl {
    pub display_url: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TweetPhoto {
    pub url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TweetVideo {
    pub poster: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Deserialize)]
    struct Expected {
        id: String,
        token: String,
        signature: HashMap<String, String>,
    }

    const EXPECTED: &str = r#"[
  {"id":"20","token":"6dq1a2xwd93","signature":{"ze8mfk":"k88uky2gg23","j1ghe1":"l489jzjbkh2l","pyx60j":"68a70akmheav","cs3zr6":"p84s16ahxl7f","fakayn":"21k8d1xsh8oz","04bfdv":"268jflo5t1gs","vntql1":"2f8yq440qrk8"}},
  {"id":"1349129669258448897","token":"39qeyy97t9x","signature":{"ne0bhv":"d1jxx8yc9pwr","9jvzfv":"5owmd1h8lytd","c4dvs8":"5xa8865wdr5x","grm81x":"148u9jwq252z","hdzoah":"bkf8ohgqy51u","h473g7":"dj6w380x7sof","rgpo2e":"ajl3t8qs6kza"}},
  {"id":"2133918292561789087","token":"567wh165pkg","signature":{"t3e7g5":"ya8n93pkpyk","4yd1k6":"xaw58r3ww2xa","3tfdx3":"163me88yvrvsi","mtie3e":"2touz7880494","tr2ml8":"2y8tb4zqm7r5","xyxw1n":"p7o583ev4bqm","h888j3":"l8zoj106ow2"}},
  {"id":"2082663972772479395","token":"51qvquz4mdz","signature":{"pyq6w5":"l489jzjbkh2l","l76xqi":"608rps4rjo7f","4cfi18":"2t6l87vrhscv","smikly":"133s867sx1hy","o9f1en":"2d9d2k8dzq3q","qgbi1s":"1ua8o83lwcsj","qczb9i":"1l58qr66mj9m","li7e8o":"iask48sp29z6"}}
]"#;

    #[test]
    fn api_url_has_expected_params() {
        for expected in serde_json::from_str::<Vec<Expected>>(EXPECTED).unwrap() {
            let mut query: HashMap<_, _> = build_api_url(&expected.id).unwrap().query_pairs().into_owned().collect();
            assert_eq!(query.remove("id"), Some(expected.id));
            assert_eq!(query.remove("lang").as_deref(), Some("en"));
            assert_eq!(query.remove("features").as_deref(), Some(FEATURES));
            assert_eq!(query.remove("token"), Some(expected.token));
            assert_eq!(query, expected.signature);
        }
    }

    #[test]
    fn error_status_returns_none() {
        for status in [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND, StatusCode::INTERNAL_SERVER_ERROR] {
            assert!(parse_tweet("20", status, r#"{"error":"Forbidden."}"#).is_none());
        }
    }

    #[test]
    fn tombstone_is_parsed() {
        let tweet = parse_tweet("20", StatusCode::OK, r#"{"__typename":"TweetTombstone"}"#).unwrap();
        assert_eq!(tweet.__typename.as_deref(), Some("TweetTombstone"));
    }
}
