//! The bearer token the webview uses with the local Ferrum server. The shell exchanges the
//! bootstrap token for it once per server run, so a restarted server gets a fresh exchange.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub enum ExchangeError {
    /// The server is still starting; ask again shortly.
    Transient(String),
    Fatal(String),
}

pub type ExchangeFuture = Pin<Box<dyn Future<Output = Result<String, ExchangeError>> + Send>>;
type Exchange = Box<dyn Fn(String, String) -> ExchangeFuture + Send + Sync>;

pub struct LocalEnvironmentAuth {
    exchange: Exchange,
    /// Counts server starts; the cached token belongs to one of them.
    run: AtomicU64,
    cached: tokio::sync::Mutex<Option<(u64, String)>>,
    retry_for: Duration,
    retry_every: Duration,
}

impl LocalEnvironmentAuth {
    pub fn new(
        exchange: impl Fn(String, String) -> ExchangeFuture + Send + Sync + 'static,
    ) -> Self {
        Self {
            exchange: Box::new(exchange),
            run: AtomicU64::new(0),
            cached: tokio::sync::Mutex::new(None),
            retry_for: Duration::from_secs(60),
            retry_every: Duration::from_millis(500),
        }
    }

    /// A new server process is starting: the token issued by the previous one is dropped.
    pub fn server_restarted(&self) {
        self.run.fetch_add(1, Ordering::SeqCst);
    }

    /// One exchange per run, even when several callers ask at once; a server that is still
    /// starting is asked again for up to a minute.
    pub async fn bearer_token(
        &self,
        http_base_url: &str,
        bootstrap_token: &str,
    ) -> Result<String, String> {
        let mut cached = self.cached.lock().await;
        let run = self.run.load(Ordering::SeqCst);
        if let Some((cached_run, token)) = cached.as_ref() {
            if *cached_run == run {
                return Ok(token.clone());
            }
        }
        let deadline = tokio::time::Instant::now() + self.retry_for;
        let token = loop {
            match (self.exchange)(http_base_url.to_string(), bootstrap_token.to_string()).await {
                Ok(token) => break token,
                Err(ExchangeError::Transient(error)) if tokio::time::Instant::now() < deadline => {
                    log::debug!("The local server is not ready for a token exchange yet: {error}");
                    tokio::time::sleep(self.retry_every).await;
                }
                Err(ExchangeError::Transient(error) | ExchangeError::Fatal(error)) => {
                    return Err(error)
                }
            }
        };
        *cached = Some((run, token.clone()));
        Ok(token)
    }
}

/// Ferrum's token endpoint: the bootstrap token is exchanged for an access token.
pub fn exchange_with_ferrum(
    client: reqwest::Client,
) -> impl Fn(String, String) -> ExchangeFuture + Send + Sync + 'static {
    move |http_base_url, bootstrap_token| {
        let client = client.clone();
        Box::pin(async move {
            let label = format!("{} Desktop", crate::brand::BRAND_NAME);
            let form = [
                (
                    "grant_type",
                    "urn:ietf:params:oauth:grant-type:token-exchange",
                ),
                ("subject_token", bootstrap_token.as_str()),
                (
                    "subject_token_type",
                    "urn:t3:params:oauth:token-type:environment-bootstrap",
                ),
                (
                    "requested_token_type",
                    "urn:ietf:params:oauth:token-type:access_token",
                ),
                ("client_label", label.as_str()),
                ("client_device_type", "desktop"),
            ];
            let response = client
                .post(format!("{http_base_url}oauth/token"))
                .form(&form)
                .send()
                .await
                .map_err(|error| ExchangeError::Transient(error.to_string()))?;
            let status = response.status();
            if matches!(status.as_u16(), 502..=504) {
                return Err(ExchangeError::Transient(format!("HTTP {status}")));
            }
            if !status.is_success() {
                return Err(ExchangeError::Fatal(format!(
                    "The local server refused the token exchange (HTTP {status})."
                )));
            }
            let body = response
                .text()
                .await
                .map_err(|error| ExchangeError::Transient(error.to_string()))?;
            #[derive(serde::Deserialize)]
            struct TokenResponse {
                access_token: String,
            }
            serde_json::from_str::<TokenResponse>(&body)
                .map(|token| token.access_token)
                .map_err(|error| {
                    ExchangeError::Fatal(format!("The local server sent no access token: {error}"))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn counting_auth() -> (LocalEnvironmentAuth, Arc<AtomicU64>) {
        let exchanges = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&exchanges);
        let auth = LocalEnvironmentAuth::new(move |_base, _bootstrap| {
            let issued = counter.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move { Ok(format!("bearer-{issued}")) })
        });
        (auth, exchanges)
    }

    #[test]
    fn reuses_the_token_within_a_run_and_exchanges_again_after_a_restart() {
        let (auth, exchanges) = counting_auth();
        tauri::async_runtime::block_on(async {
            let base = "http://127.0.0.1:3773/";
            let first = auth.bearer_token(base, "bootstrap").await.unwrap();
            assert_eq!(auth.bearer_token(base, "bootstrap").await.unwrap(), first);
            assert_eq!(exchanges.load(Ordering::SeqCst), 1);

            auth.server_restarted();
            let fresh = auth.bearer_token(base, "bootstrap").await.unwrap();
            assert_ne!(fresh, first);
            assert_eq!(exchanges.load(Ordering::SeqCst), 2);
        });
    }
}
