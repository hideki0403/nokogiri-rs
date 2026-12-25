use crate::config::CONFIG;
use once_cell::sync::Lazy;
use redis::{AsyncCommands, Client, RedisResult, aio::MultiplexedConnection};
use sha2::{Digest, Sha256};
use std::process;

static REDIS_CLIENT: Lazy<Option<Client>> = Lazy::new(|| {
    let cache_config = &CONFIG.cache;
    if !cache_config.enabled {
        tracing::info!("Cache is disabled");
        return None;
    }

    let mut connection_url = "redis://".to_string();
    if cache_config.username.is_some() || cache_config.password.is_some() {
        let username = cache_config.username.as_ref().map_or("", String::as_str);
        let password = cache_config.password.as_ref().map_or("", String::as_str);
        connection_url.push_str(&format!("{}:{}@", username, password));
    }

    connection_url.push_str(&format!("{}:{}", cache_config.host, cache_config.port));
    if let Some(db) = cache_config.db {
        connection_url.push_str(&format!("/{}", db));
    }

    match Client::open(connection_url) {
        Ok(client) => Some(client),
        Err(e) => {
            tracing::error!("Failed to create Redis client: {}", e);
            process::exit(1);
        }
    }
});

pub async fn check_connection() {
    let Some(client) = REDIS_CLIENT.as_ref() else {
        return;
    };

    let result: RedisResult<()> = async { client.get_multiplexed_async_connection().await?.ping().await }.await;
    if let Err(e) = result {
        tracing::error!("Failed to connect to Redis server: {}", e);
        process::exit(1);
    }

    tracing::info!("Connected to Redis server");
}

async fn connect() -> Option<MultiplexedConnection> {
    REDIS_CLIENT
        .as_ref()?
        .get_multiplexed_async_connection()
        .await
        .inspect_err(|e| tracing::error!("Failed to get Redis connection: {}", e))
        .ok()
}

fn generate_key(category: &str, identifier: &str) -> String {
    let mut key = String::new();

    if let Some(prefix) = &CONFIG.cache.prefix {
        key.push_str(prefix);
        key.push(':');
    }

    key.push_str(&format!("nokogiri:{}:{:x}", category, Sha256::digest(identifier)));
    key
}

fn generate_summarize_key(url: &str, lang: Option<String>, user_agent: Option<&str>) -> String {
    let lang = lang.unwrap_or(CONFIG.general.default_lang.clone());
    generate_key("summarize", &format!("{url}\n{lang}\n{user_agent:?}"))
}

pub async fn get_summarize_cache(url: &str, lang: Option<String>, user_agent: Option<&str>) -> Option<String> {
    let mut connection = connect().await?;
    let key = generate_summarize_key(url, lang, user_agent);

    tracing::debug!("Checking cache for key: {}", key);
    connection.get(&key).await.ok()
}

pub async fn set_summarize_cache(url: &str, lang: Option<String>, user_agent: Option<&str>, content: &str, ttl: &u64) {
    if ttl == &0 {
        tracing::debug!("TTL is 0, not setting cache");
        return;
    }

    let Some(mut connection) = connect().await else {
        return;
    };

    let key = generate_summarize_key(url, lang, user_agent);

    let mut ttl = ttl;
    if ttl > &86400 {
        tracing::debug!("TTL is greater than 86400 seconds (1 day), capping to 86400");
        ttl = &86400;
    }

    tracing::debug!("Setting cache for key: {} with TTL: {} seconds", key, ttl);
    match connection.set_ex::<&String, &str, String>(&key, content, *ttl).await {
        Ok(_) => (),
        Err(e) => {
            tracing::error!("Failed to set cache for key {}: {}", key, e);
        }
    }
}

pub async fn get_robotstxt_cache(domain: &str) -> Option<String> {
    let mut connection = connect().await?;
    let key = generate_key("robotstxt", domain);
    tracing::debug!("Checking robots.txt cache for key: {}", key);
    connection.get(&key).await.ok()
}

pub async fn set_robotstxt_cache(domain: &str, content: &str) {
    let Some(mut connection) = connect().await else {
        return;
    };

    let key = generate_key("robotstxt", domain);
    tracing::debug!("Setting robots.txt cache for key: {key} ({domain})");

    match connection.set_ex::<&String, &str, String>(&key, content, 86400).await {
        Ok(_) => (),
        Err(e) => {
            tracing::error!("Failed to set robots.txt cache for key {}: {}", key, e);
        }
    }
}
