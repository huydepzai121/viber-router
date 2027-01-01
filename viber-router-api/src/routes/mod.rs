use axum::Router;
use axum::http::{HeaderName, Method};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{RwLock, mpsc};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

pub mod admin;
mod health;
pub mod key_parser;
mod llm;
mod proxy;
mod public;

use crate::log_buffer::ProxyLogEntry;
use crate::models::Model;
use crate::ttft_buffer::TtftLogEntry;
use crate::uptime_buffer::UptimeCheckEntry;
use crate::usage_buffer::TokenUsageEntry;

/// Prices (USD per 1M tokens) for requests whose prompt exceeds `threshold_tokens`.
#[derive(Debug, Clone)]
pub struct LongContextPricing {
    pub threshold_tokens: i32,
    pub input_1m_usd: f64,
    pub output_1m_usd: f64,
    pub cache_write_1m_usd: f64,
    pub cache_write_1h_1m_usd: f64,
    pub cache_read_1m_usd: f64,
}

#[derive(Debug, Clone)]
pub struct ModelPricing {
    pub input_1m_usd: f64,
    pub output_1m_usd: f64,
    pub cache_write_1m_usd: f64,
    pub cache_write_1h_1m_usd: f64,
    pub cache_read_1m_usd: f64,
    pub long_context: Option<LongContextPricing>,
}

impl ModelPricing {
    /// Returns `None` unless the model has both base input and output prices.
    /// Unset long-context prices fall back to the matching base price.
    /// An unset 1h cache write price falls back to the 5m price of the same tier first.
    fn from_model(m: &Model) -> Option<Self> {
        let input_1m_usd = m.input_1m_usd?;
        let output_1m_usd = m.output_1m_usd?;
        let cache_write_1m_usd = m.cache_write_1m_usd.unwrap_or(0.0);
        let cache_write_1h_1m_usd = m.cache_write_1h_1m_usd.unwrap_or(cache_write_1m_usd);
        let cache_read_1m_usd = m.cache_read_1m_usd.unwrap_or(0.0);
        Some(Self {
            input_1m_usd,
            output_1m_usd,
            cache_write_1m_usd,
            cache_write_1h_1m_usd,
            cache_read_1m_usd,
            long_context: m
                .long_context_threshold_tokens
                .map(|threshold_tokens| LongContextPricing {
                    threshold_tokens,
                    input_1m_usd: m.long_context_input_1m_usd.unwrap_or(input_1m_usd),
                    output_1m_usd: m.long_context_output_1m_usd.unwrap_or(output_1m_usd),
                    cache_write_1m_usd: m
                        .long_context_cache_write_1m_usd
                        .unwrap_or(cache_write_1m_usd),
                    cache_write_1h_1m_usd: m
                        .long_context_cache_write_1h_1m_usd
                        .or(m.long_context_cache_write_1m_usd)
                        .unwrap_or(cache_write_1h_1m_usd),
                    cache_read_1m_usd: m
                        .long_context_cache_read_1m_usd
                        .unwrap_or(cache_read_1m_usd),
                }),
        })
    }
}

pub type PricingCache = Arc<RwLock<HashMap<String, ModelPricing>>>;
pub type UnlockedServers = Arc<RwLock<HashSet<Uuid>>>;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub redis: deadpool_redis::Pool,
    pub admin_token: String,
    pub http_client: reqwest::Client,
    pub log_tx: mpsc::Sender<ProxyLogEntry>,
    pub ttft_tx: mpsc::Sender<TtftLogEntry>,
    pub usage_tx: mpsc::Sender<TokenUsageEntry>,
    pub uptime_tx: mpsc::Sender<UptimeCheckEntry>,
    pub pricing_cache: PricingCache,
    pub unlocked_servers: UnlockedServers,
}

pub async fn refresh_pricing_cache(db: &PgPool, cache: &PricingCache) {
    let rows = sqlx::query_as::<_, Model>("SELECT * FROM models")
        .fetch_all(db)
        .await;

    match rows {
        Ok(models) => {
            let map = models
                .into_iter()
                .filter_map(|m| ModelPricing::from_model(&m).map(|p| (m.name, p)))
                .collect();
            *cache.write().await = map;
            tracing::debug!("Refreshed pricing cache");
        }
        Err(e) => tracing::warn!("Failed to refresh pricing cache: {e}"),
    }
}

pub fn router(state: AppState) -> Router {
    let spa_dir = std::env::var("SPA_DIR").unwrap_or_else(|_| "./dist/spa".into());
    let index = format!("{}/index.html", spa_dir);
    let serve_spa = ServeDir::new(&spa_dir).not_found_service(ServeFile::new(&index));

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            HeaderName::from_static("content-type"),
            HeaderName::from_static("x-api-key"),
            HeaderName::from_static("authorization"),
            HeaderName::from_static("anthropic-version"),
            HeaderName::from_static("anthropic-beta"),
            HeaderName::from_static("anthropic-dangerous-direct-browser-access"),
            HeaderName::from_static("x-stainless-lang"),
            HeaderName::from_static("x-stainless-package-version"),
            HeaderName::from_static("x-stainless-os"),
            HeaderName::from_static("x-stainless-arch"),
            HeaderName::from_static("x-stainless-runtime"),
            HeaderName::from_static("x-stainless-runtime-version"),
            HeaderName::from_static("x-stainless-retry-count"),
            HeaderName::from_static("x-stainless-timeout"),
            HeaderName::from_static("x-stainless-helper-method"),
        ])
        .expose_headers([
            HeaderName::from_static("request-id"),
            HeaderName::from_static("anthropic-ratelimit-requests-limit"),
            HeaderName::from_static("anthropic-ratelimit-requests-remaining"),
            HeaderName::from_static("anthropic-ratelimit-requests-reset"),
            HeaderName::from_static("anthropic-ratelimit-tokens-limit"),
            HeaderName::from_static("anthropic-ratelimit-tokens-remaining"),
            HeaderName::from_static("anthropic-ratelimit-tokens-reset"),
        ])
        .max_age(Duration::from_secs(86400));

    Router::new()
        .route("/health", axum::routing::get(health::health_check))
        .nest("/api/admin", admin::router(state.clone()))
        .nest("/api/public", public::router())
        .nest("/api/v1/llm", llm::router())
        .nest("/v1", proxy::router().layer(cors))
        .with_state(state)
        .fallback_service(serve_spa)
}
