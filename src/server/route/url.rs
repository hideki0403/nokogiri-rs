use crate::{
    config::CONFIG,
    core::summary::{def::SummarizeArguments, summary},
    server::AppResult,
};
use axum::{Json, extract::Query, http::HeaderMap, response::IntoResponse};
use reqwest::StatusCode;
use serde::Deserialize;
use url::Url;
use urlencoding::decode;

#[derive(Deserialize, Debug)]
pub struct ReqParams {
    url: Option<String>,
    lang: Option<String>,
    #[serde(rename = "userAgent")]
    user_agent: Option<String>,
    // #[serde(rename = "followRedirects")]
    // follow_redirects: Option<bool>,
    // #[serde(rename = "responseTimeout")]
    // response_timeout: Option<u64>,
    // #[serde(rename = "operationTimeout")]
    // operation_timeout: Option<u64>,
    // #[serde(rename = "contentLengthLimit")]
    // content_length_limit: Option<usize>,
    // #[serde(rename = "contentLengthRequired")]
    // content_length_required: Option<bool>,
    #[serde(rename = "secretKey")]
    secret_key: Option<String>,
}

pub async fn handler(req_headers: HeaderMap, Query(params): Query<ReqParams>) -> AppResult<impl IntoResponse> {
    let url_str = params.url;
    if url_str.is_none() {
        return Ok((StatusCode::BAD_REQUEST, "Missing 'url' parameter").into_response());
    }

    let secret_key = &CONFIG.security.secret_key;
    if !secret_key.is_empty() {
        let provided_key = if let Some(k) = params.secret_key {
            Some(k)
        } else {
            req_headers
                .get("x-secret-key")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
                .or_else(|| {
                    req_headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.strip_prefix("Bearer "))
                        .map(str::to_string)
                })
        };

        if provided_key.as_deref() != Some(secret_key.as_str()) {
            return Ok((StatusCode::UNAUTHORIZED, "Invalid secret key").into_response());
        }
    }

    let url_string = url_str.unwrap();
    let decoded_url = decode(&url_string);
    if decoded_url.is_err() {
        return Ok((StatusCode::BAD_REQUEST, "URL Decode failed").into_response());
    }

    let url = Url::parse(decoded_url.unwrap().as_ref());
    if url.is_err() {
        return Ok((StatusCode::BAD_REQUEST, "Invalid URL").into_response());
    }
    let url = url.unwrap();

    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https") {
        return Ok((StatusCode::BAD_REQUEST, "Only http and https are supported").into_response());
    }

    let arguments = SummarizeArguments {
        url: url.clone(),
        lang: params.lang,
        user_agent: params.user_agent,
        // follow_redirects: params.follow_redirects,
        // response_timeout: params.response_timeout,
        // operation_timeout: params.operation_timeout,
        // content_length_limit: params.content_length_limit,
        // content_length_required: params.content_length_required,
    };

    let cache_scope = if secret_key.is_empty() { "public" } else { "private" };
    let mut headers = HeaderMap::new();
    let summary = summary(arguments).await;

    if summary.is_none() {
        headers.insert("Cache-Control", format!("{cache_scope}, max-age=3600").parse().unwrap());
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, headers, "Failed to summarize the URL").into_response());
    }

    let response = Json(summary.unwrap()).into_response();

    headers.insert("Cache-Control", format!("{cache_scope}, max-age=604800").parse().unwrap());
    Ok((headers, response).into_response())
}
