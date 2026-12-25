use axum::{
    body::Body,
    http::{Request, Uri},
    middleware::Next,
    response::Response,
};
use url::form_urlencoded;

#[derive(Clone)]
pub struct RequestLogger {
    pub uri: String,
    pub method: String,
}

pub async fn request_logger(request: Request<Body>, next: Next) -> Response {
    let request_logger = RequestLogger {
        uri: mask_secret_key(request.uri()),
        method: request.method().to_string(),
    };

    let mut response = next.run(request).await;
    response.extensions_mut().insert(request_logger);
    response
}

pub fn mask_secret_key(uri: &Uri) -> String {
    let Some(query) = uri.query() else {
        return uri.to_string();
    };

    let masked: Vec<&str> = query
        .split('&')
        .map(|pair| match form_urlencoded::parse(pair.as_bytes()).next() {
            Some((name, _)) if name == "secretKey" => "secretKey=***",
            _ => pair,
        })
        .collect();

    format!("{}?{}", uri.path(), masked.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_key_is_masked() {
        for (uri, expected) in [
            ("/url?url=http://a.test/&secretKey=abc", "/url?url=http://a.test/&secretKey=***"),
            ("/url?secretKey=abc&lang=ja", "/url?secretKey=***&lang=ja"),
            ("/url?secret%4Bey=abc", "/url?secretKey=***"),
            ("/url?url=http%3A%2F%2Fa.test%2F&lang=ja", "/url?url=http%3A%2F%2Fa.test%2F&lang=ja"),
            ("/robots.txt", "/robots.txt"),
        ] {
            assert_eq!(mask_secret_key(&uri.parse().unwrap()), expected);
        }
    }
}
