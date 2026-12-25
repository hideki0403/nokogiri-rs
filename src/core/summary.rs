use crate::{
    config::CONFIG,
    core::{cache, summary::def::SummarizeArguments},
};
use language_tags::LanguageTag;
use once_cell::sync::Lazy;
use std::time::Duration;
use tokio::time::timeout;

pub mod def;
pub mod handler;
pub mod selector;
pub mod summarize;
pub mod utility;

static ACTIVE_HANDLERS: Lazy<Vec<&'static dyn def::SummalyHandler>> = Lazy::new(|| {
    let mut handlers: Vec<&dyn def::SummalyHandler> = handler::CUSTOM_HANDLERS
        .iter()
        .filter(|handler| !CONFIG.plugins.disabled.contains(&handler.id().to_string()))
        .copied()
        .collect();

    handlers.push(handler::DEFAULT_HANDLER);
    handlers
});

pub async fn summary(args: SummarizeArguments) -> Option<def::SummaryResult> {
    let url = &args.url;
    let mut lang = args.lang.clone();

    if let Some(ref l) = lang {
        let parsed_tag = LanguageTag::parse(l);
        if parsed_tag.is_err() {
            tracing::error!("Invalid language code: {}", l);
            return None;
        }

        let mut tag = parsed_tag.unwrap().into_string();
        if tag == "ja-KS" {
            tag = "ja-JP".to_string();
        }

        lang = Some(tag);
    }

    let user_agent = args.user_agent.as_deref();
    let cache = cache::get_summarize_cache(url.as_str(), lang.clone(), user_agent).await;
    if let Some(cached) = cache {
        tracing::debug!("Cache hit for URL: {}", url);
        return serde_json::from_str(&cached).ok();
    }

    for handler in ACTIVE_HANDLERS.iter() {
        if handler.test(url) {
            tracing::debug!("Using handler: {}", handler.id());

            let operation_timeout = Duration::from_millis(CONFIG.general.operation_timeout);
            let result = timeout(operation_timeout, handler.summarize(&args))
                .await
                .inspect_err(|_| tracing::error!("Operation timed out (URL: {})", url))
                .ok()
                .flatten();

            let summary = match result {
                Some(mut s) => {
                    if s.summary.url.is_none() {
                        s.summary.url = Some(url.as_str().to_string());
                    }

                    let serialized = serde_json::to_string(&s.summary).ok()?;
                    cache::set_summarize_cache(url.as_str(), lang.clone(), user_agent, &serialized, &s.cache_ttl.clamp(300, 86400)).await;
                    Some(s.summary)
                }
                None => {
                    cache::set_summarize_cache(url.as_str(), lang.clone(), user_agent, "null", &300).await;
                    None
                }
            };

            return summary;
        }
    }
    None
}
