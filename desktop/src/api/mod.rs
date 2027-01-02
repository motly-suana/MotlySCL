// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

pub mod auth;
pub mod catalog;
pub mod feed;
pub mod hls_crypto;
pub mod importer;
pub mod lyrics;
pub mod made_for_you;
pub mod oauth_login;
pub mod oauth_stream;
pub mod play_history;
pub mod stream;
pub mod users;
pub mod youtube_import;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT,
};
use reqwest::{Client, Method, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::{Mutex, RwLock};

use crate::config::{normalize_oauth_api_host, normalize_oauth_token};

pub const SC_BASE_URL: &str = "https://soundcloud.com";
pub const SC_API_V2: &str = "https://api-v2.soundcloud.com";
pub const MOTLY_AUTH_API_HOST: &str = "https://motlysuana.org";
pub const SC_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const CLIENT_ID_MIN_REFRESH: Duration = Duration::from_secs(30);

/// Resolves the single OAuth gateway host for an active session so credentials
/// are only ever sent to `https://motlysuana.org` or an explicitly configured
/// self-hosted HTTPS gateway — never to third-party fallback hosts.
pub fn resolve_session_host(pinned_host: Option<&str>) -> String {
    pinned_host
        .and_then(normalize_oauth_api_host)
        .unwrap_or_else(|| MOTLY_AUTH_API_HOST.to_string())
}

#[derive(Debug)]
pub(crate) enum WebDiscoverRequestError {
    Unauthorized,
    Other(String),
}

/// `rustls 0.23.48` deprecated `ring::default_provider` in favor of post-quantum `aws-lc-rs`,
/// which needs CMake/C++ tooling we deliberately avoid for clean static cross-platform builds.
#[allow(deprecated)]
fn ring_crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::ring::default_provider()))
}

/// Process-wide shared `rustls::ClientConfig` (`RootCertStore` + `WebPkiServerVerifier` +
/// `ring` `CryptoProvider` + 256-slot TLS session resumption cache) reused across every
/// HTTPS `reqwest::Client` in MotlySCL so multiple clients never duplicate parsed root CAs
/// or session caches in private heap.
pub fn shared_rustls_client_config() -> &'static rustls::ClientConfig {
    static TLS_CFG: OnceLock<rustls::ClientConfig> = OnceLock::new();
    TLS_CFG.get_or_init(|| {
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = ring_crypto_provider();
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("valid default TLS versions")
            .with_root_certificates(root_store)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        tls
    })
}

/// Fail-closed zero-root `rustls::ClientConfig` for plain-HTTP LAN clients (e.g. DLNA UPnP)
/// so `reqwest` with `rustls-tls-manual-roots-no-provider` never panics and allocates 0 root CAs.
pub(crate) fn empty_roots_rustls_client_config() -> rustls::ClientConfig {
    let provider = ring_crypto_provider();
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("valid default TLS versions")
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    tls
}

/// Shared unit-test `reqwest::Client` configured with `shared_rustls_client_config`
/// (required when `reqwest` uses `rustls-tls-manual-roots-no-provider`).
#[cfg(test)]
pub(crate) fn test_http_client() -> Client {
    Client::builder()
        .use_preconfigured_tls(shared_rustls_client_config().clone())
        .build()
        .expect("valid test reqwest client")
}

/// RFC 3986 percent-encoder (`A-Za-z0-9-_.~` unreserved, UTF-8 uppercase `%XX`, space as `%20`)
/// safe for both URL path segments and query parameter values.
pub(crate) fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn build_neutral_default_headers() -> HeaderMap {
    let mut default_headers = HeaderMap::new();
    default_headers.insert(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT));
    default_headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
    default_headers
}

pub(crate) fn build_no_redirect_http_client() -> Client {
    Client::builder()
        .https_only(true)
        .use_preconfigured_tls(shared_rustls_client_config().clone())
        .default_headers(build_neutral_default_headers())
        .redirect(reqwest::redirect::Policy::none())
        .tcp_nodelay(true)
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(12))
        .build()
        .expect("Failed to build no-redirect HTTP client")
}

/// Direct SoundCloud API v2 client supporting both `oauth_token` (direct api-v2 non-DRM HQ)
/// and one-click `oauth_session_id` (OAuth Allow flow via `motlysuana.org` or self-hosted gateway),
/// plus an optional secondary `web_discover_token` strictly scoped to read-only Discover/history
/// endpoints when paired with an OAuth 1-click primary session.
#[derive(Clone)]
pub struct SoundCloudClient {
    pub(crate) http: Client,
    pub(crate) no_redirect_http: Arc<OnceLock<Client>>,
    pub(crate) oauth_token: Arc<RwLock<Option<String>>>,
    pub(crate) oauth_session_id: Arc<RwLock<Option<String>>>,
    pub(crate) web_discover_token: Arc<RwLock<Option<String>>>,
    pub(crate) gateway_base_url: Arc<RwLock<Option<String>>>,
    pub(crate) client_id: Arc<RwLock<Option<String>>>,
    pub(crate) user_id: Arc<RwLock<Option<u64>>>,
    pub(crate) refresh_gate: Arc<Mutex<Option<Instant>>>,
}

impl SoundCloudClient {
    pub fn new(oauth_token: Option<String>, client_id: Option<String>) -> Result<Self, String> {
        // Single clean neutral HTTP client (zero default Authorization/Origin/Referer headers)
        // shared across API, CDN media, and artwork traffic, backed by `shared_rustls_client_config`
        // so only one TLS root-cert store and session cache ever lives in RAM.
        let http = Client::builder()
            .https_only(true)
            .use_preconfigured_tls(shared_rustls_client_config().clone())
            .default_headers(build_neutral_default_headers())
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let clean_token = oauth_token.as_deref().and_then(normalize_oauth_token);
        let clean_cid = client_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());

        Ok(Self {
            http,
            no_redirect_http: Arc::new(OnceLock::new()),
            oauth_token: Arc::new(RwLock::new(clean_token)),
            oauth_session_id: Arc::new(RwLock::new(None)),
            web_discover_token: Arc::new(RwLock::new(None)),
            gateway_base_url: Arc::new(RwLock::new(None)),
            client_id: Arc::new(RwLock::new(clean_cid)),
            user_id: Arc::new(RwLock::new(None)),
            refresh_gate: Arc::new(Mutex::new(None)),
        })
    }

    /// Builds a request attaching SoundCloud API headers (`Accept`, `Origin`, `Referer`)
    /// strictly when `url` points to a verified SoundCloud origin.
    pub(crate) fn sc_api_request(&self, method: Method, url: &str) -> reqwest::RequestBuilder {
        Self::attach_sc_api_headers(self.http.request(method, url), url)
    }

    /// Redirect-free variant of [`Self::sc_api_request`] for credentialed key/token endpoints
    /// where HTTP 30x redirects must never be followed automatically.
    pub(crate) fn sc_no_redirect_api_request(
        &self,
        method: Method,
        url: &str,
    ) -> reqwest::RequestBuilder {
        Self::attach_sc_api_headers(self.no_redirect_http_ref().request(method, url), url)
    }

    fn attach_sc_api_headers(
        mut req: reqwest::RequestBuilder,
        url: &str,
    ) -> reqwest::RequestBuilder {
        if is_trusted_soundcloud_auth_url(url) {
            req = req
                .header(ACCEPT, "application/json, text/javascript, */*; q=0.01")
                .header(ORIGIN, SC_BASE_URL)
                .header(REFERER, "https://soundcloud.com/");
        }
        req
    }

    pub(crate) fn no_redirect_http_ref(&self) -> &Client {
        self.no_redirect_http
            .get_or_init(build_no_redirect_http_client)
    }

    pub fn no_redirect_http_client(&self) -> Client {
        self.no_redirect_http_ref().clone()
    }

    pub(crate) fn no_redirect_http_slot(&self) -> Arc<OnceLock<Client>> {
        Arc::clone(&self.no_redirect_http)
    }

    pub async fn set_oauth_token(&self, token: Option<String>) {
        let clean = token.as_deref().and_then(normalize_oauth_token);
        *self.oauth_token.write().await = clean;
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_session_id(&self, session_id: Option<String>) {
        let clean = session_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "undefined" && s != "null");
        *self.oauth_session_id.write().await = clean;
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_api_host(&self, host: Option<String>) {
        let clean = host.as_deref().and_then(normalize_oauth_api_host);
        *self.gateway_base_url.write().await = clean;
    }

    pub async fn set_web_discover_token(&self, token: Option<String>) {
        let clean = token.as_deref().and_then(normalize_oauth_token);
        *self.web_discover_token.write().await = clean;
    }

    pub async fn has_web_discover_token(&self) -> bool {
        self.web_discover_token.read().await.is_some()
    }

    pub(crate) async fn web_discover_token_value(&self) -> Option<String> {
        self.web_discover_token.read().await.clone()
    }

    pub(crate) async fn active_gateway_url(&self) -> String {
        let guard = self.gateway_base_url.read().await;
        resolve_session_host(guard.as_deref())
    }

    /// Best-effort server-side session revocation (`POST /auth/logout` on `motly-auth-api`).
    pub async fn logout_remote_session(
        http: Client,
        session_id: String,
        pinned_host: Option<String>,
    ) {
        let host = resolve_session_host(pinned_host.as_deref());
        let Ok(host_tail) = strip_https_prefix(&host) else {
            return;
        };
        let url = format!("https://{host_tail}/auth/logout");
        let _ = http
            .post(&url)
            .header("x-session-id", &session_id)
            .timeout(Duration::from_secs(6))
            .send()
            .await;
    }

    pub async fn set_user_id(&self, id: Option<u64>) {
        *self.user_id.write().await = id;
    }

    pub async fn current_client_id(&self) -> Option<String> {
        self.client_id.read().await.clone()
    }

    pub async fn current_session_id(&self) -> Option<String> {
        self.oauth_session_id.read().await.clone()
    }

    pub async fn has_direct_token(&self) -> bool {
        self.oauth_token.read().await.is_some()
    }

    pub(crate) async fn oauth_token_value(&self) -> Option<String> {
        self.oauth_token.read().await.clone()
    }

    pub(crate) async fn get_or_fetch_client_id(&self) -> Result<String, String> {
        if let Some(cid) = self.client_id.read().await.clone() {
            return Ok(cid);
        }
        self.coalesced_refresh_client_id(None).await
    }

    pub(crate) async fn coalesced_refresh_client_id(
        &self,
        failed_id: Option<&str>,
    ) -> Result<String, String> {
        let mut gate = self.refresh_gate.lock().await;
        if let Some(last) = *gate {
            if let Some(cached) = self.client_id.read().await.clone() {
                if last.elapsed() < CLIENT_ID_MIN_REFRESH || failed_id.is_some_and(|f| f != cached)
                {
                    return Ok(cached);
                }
            }
        }
        let cid = auth::scrape_client_id(&self.http).await?;
        *self.client_id.write().await = Some(cid.clone());
        *gate = Some(Instant::now());
        Ok(cid)
    }

    /// Sends an authenticated SoundCloud API request and automatically refreshes
    /// `client_id` once if SoundCloud rejects a stale `client_id` with 401/403.
    pub(crate) async fn api_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<T, String> {
        let (status, bytes) = self.api_request_bytes(method, url_without_cid).await?;
        decode_json_body::<T>(status, &bytes)
    }

    /// Non-generic transport backing [`Self::api_request_json`] so the async auth/retry/read
    /// state machine compiles once instead of monomorphizing per response DTO.
    async fn api_request_bytes(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<(StatusCode, Vec<u8>), String> {
        if !is_trusted_soundcloud_auth_url(url_without_cid) {
            return Err("Refusing untrusted SoundCloud API URL".to_string());
        }
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_bytes_with_cid(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(val) => Ok(val),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                // Only retry if scraping yields a different client_id; otherwise the OAuth token itself is rejected.
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_bytes_with_cid(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    pub(crate) async fn api_send_empty(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<(), String> {
        if !is_trusted_soundcloud_auth_url(url_without_cid) {
            return Err("Refusing untrusted SoundCloud API URL".to_string());
        }
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_empty_with_cid(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(()) => Ok(()),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_empty_with_cid(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    /// Sends a read-only GET to a strictly path-allowlisted `api-v2.soundcloud.com`
    /// Discover/history/me endpoint authenticated with the secondary `web_discover_token`
    /// (or an unpersisted `token_override` during pre-save account-ID verification).
    ///
    /// Never attaches `web_discover_token` to public search/charts/stream/hydration routes,
    /// and classifies definitive HTTP 401 separately so an expired secondary token degrades
    /// Discover Boost gracefully without ever logging out the primary OAuth 1-click session.
    pub(crate) async fn api_request_web_discover_json<T: DeserializeOwned>(
        &self,
        url_without_cid: &str,
        token_override: Option<&str>,
    ) -> Result<T, WebDiscoverRequestError> {
        let (status, bytes) = self
            .api_request_web_discover_bytes(url_without_cid, token_override)
            .await?;
        decode_json_body::<T>(status, &bytes).map_err(WebDiscoverRequestError::Other)
    }

    async fn api_request_web_discover_bytes(
        &self,
        url_without_cid: &str,
        token_override: Option<&str>,
    ) -> Result<(StatusCode, Vec<u8>), WebDiscoverRequestError> {
        if !is_allowed_web_discover_url(url_without_cid) {
            return Err(WebDiscoverRequestError::Other(
                "Refusing disallowed Web Discover API URL".to_string(),
            ));
        }
        let token = match token_override {
            Some(raw) => raw.to_string(),
            None => self
                .web_discover_token_value()
                .await
                .ok_or(WebDiscoverRequestError::Unauthorized)?,
        };
        let cid = self
            .get_or_fetch_client_id()
            .await
            .map_err(WebDiscoverRequestError::Other)?;
        match self
            .send_bytes_with_explicit_auth(Method::GET, url_without_cid, &cid, Some(&token))
            .await
        {
            Ok(val) => Ok(val),
            Err((Some(StatusCode::UNAUTHORIZED), first_err)) => {
                // Retry once ONLY if scraping yields a different public client_id; otherwise
                // the secondary web_discover_token itself is expired/revoked.
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(WebDiscoverRequestError::Unauthorized),
                };
                match self
                    .send_bytes_with_explicit_auth(
                        Method::GET,
                        url_without_cid,
                        &new_cid,
                        Some(&token),
                    )
                    .await
                {
                    Ok(val) => Ok(val),
                    Err((Some(StatusCode::UNAUTHORIZED), _)) => {
                        Err(WebDiscoverRequestError::Unauthorized)
                    }
                    Err((_, err)) => Err(WebDiscoverRequestError::Other(if err.is_empty() {
                        first_err
                    } else {
                        err
                    })),
                }
            }
            Err((_, err)) => Err(WebDiscoverRequestError::Other(err)),
        }
    }

    async fn send_bytes_with_cid(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<(StatusCode, Vec<u8>), (Option<StatusCode>, String)> {
        let tok = self.oauth_token.read().await.clone();
        self.send_bytes_with_explicit_auth(method, url, cid, tok.as_deref())
            .await
    }

    async fn send_bytes_with_explicit_auth(
        &self,
        method: Method,
        url: &str,
        cid: &str,
        oauth_tok: Option<&str>,
    ) -> Result<(StatusCode, Vec<u8>), (Option<StatusCode>, String)> {
        let full_url = append_client_id(url, cid);
        let tail = strip_https_prefix(&full_url).map_err(|e| (None, e))?;
        let https_url = format!("https://{tail}");
        let mut req = self.sc_api_request(method, &https_url);
        if is_trusted_soundcloud_auth_url(&https_url) {
            if let Some(tok) = oauth_tok {
                req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {}", e.without_url())))?;
        let status = resp.status();
        if !status.is_success() {
            let body = read_truncated_text(resp, MAX_API_ERROR_BYTES).await;
            let detail = if body.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                let snippet: String = body.trim().chars().take(160).collect();
                format!("HTTP {status}: {snippet}")
            };
            return Err((Some(status), detail));
        }
        let bytes = read_bounded_json_bytes(resp)
            .await
            .map_err(|e| (Some(status), e))?;
        Ok((status, bytes))
    }

    async fn send_empty_with_cid(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<(), (Option<StatusCode>, String)> {
        let full_url = append_client_id(url, cid);
        let tail = strip_https_prefix(&full_url).map_err(|e| (None, e))?;
        let https_url = format!("https://{tail}");
        let mut req = self.sc_api_request(method, &https_url);
        if is_trusted_soundcloud_auth_url(&https_url) {
            if let Some(tok) = self.oauth_token.read().await.as_deref() {
                req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {}", e.without_url())))?;
        let status = resp.status();
        if !status.is_success() {
            return Err((Some(status), format!("HTTP {status}")));
        }
        Ok(())
    }

    pub(crate) async fn scnative_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, String> {
        let (status, bytes) = self.scnative_request_bytes(method, path, body).await?;
        decode_json_body::<T>(status, &bytes)
    }

    async fn scnative_request_bytes(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(StatusCode, Vec<u8>), String> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err("Invalid OAuth gateway request path".to_string());
        }
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let host = self.active_gateway_url().await;
        let host_tail = strip_https_prefix(&host)?;
        let url = format!("https://{host_tail}{path}");
        let mut req = self
            .no_redirect_http_ref()
            .request(method, &url)
            .header("x-session-id", &sid)
            .timeout(Duration::from_secs(12));
        if let Some(ref b) = body {
            let payload = serde_json::to_vec(b)
                .map_err(|e| format!("Failed to serialize request body: {e}"))?;
            req = req
                .header(CONTENT_TYPE, "application/json")
                .body(payload);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let status = resp.status();
                let bytes = read_bounded_json_bytes(resp).await?;
                Ok((status, bytes))
            }
            Ok(resp) => Err(format!("HTTP {}", resp.status())),
            Err(e) => Err(format!("Network error: {}", e.without_url())),
        }
    }

    pub(crate) async fn scnative_send_empty(
        &self,
        method: Method,
        path: &str,
    ) -> Result<(), String> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err("Invalid OAuth gateway request path".to_string());
        }
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let host = self.active_gateway_url().await;
        let host_tail = strip_https_prefix(&host)?;
        let url = format!("https://{host_tail}{path}");
        match self
            .no_redirect_http_ref()
            .request(method, &url)
            .header("x-session-id", &sid)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => Ok(()),
            Ok(resp) => Err(format!("HTTP {}", resp.status())),
            Err(e) => Err(format!("Network error: {}", e.without_url())),
        }
    }
}

const MAX_API_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_API_ERROR_BYTES: usize = 8 * 1024;
const MAX_BOUNDED_PREALLOC_BYTES: usize = 4 * 1024 * 1024;

/// Validates an optional `Content-Length` header against `max_bytes` and returns a safe
/// pre-allocation capacity capped at `4 MiB` so valid responses avoid repeated `Vec` growth
/// while oversized responses fail fast before reading the body.
fn checked_bounded_prealloc(content_length: Option<u64>, max_bytes: usize) -> Result<usize, String> {
    let Some(cl) = content_length else {
        return Ok(0);
    };
    if cl > max_bytes as u64 {
        return Err(format!(
            "Response body Content-Length ({cl}) exceeded {max_bytes} byte safety limit"
        ));
    }
    let cap = usize::try_from(cl)
        .unwrap_or(max_bytes)
        .min(max_bytes)
        .min(MAX_BOUNDED_PREALLOC_BYTES);
    Ok(cap)
}

pub(crate) async fn read_bounded_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let initial_cap = checked_bounded_prealloc(resp.content_length(), max_bytes)?;
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Network error reading response body: {}", e.without_url()))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "Response body exceeded {max_bytes} byte safety limit"
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub(crate) async fn read_bounded_json_bytes(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    read_bounded_bytes(resp, MAX_API_JSON_BYTES).await
}

async fn read_truncated_text(mut resp: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::with_capacity(max_bytes.min(4096));
    while let Ok(Some(chunk)) = resp.chunk().await {
        let rem = max_bytes.saturating_sub(buf.len());
        if rem == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(rem)]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub(crate) fn decode_json_body<T: DeserializeOwned>(
    status: StatusCode,
    bytes: &[u8],
) -> Result<T, String> {
    serde_json::from_slice::<T>(bytes).map_err(|e| {
        let preview: String = String::from_utf8_lossy(&bytes[..bytes.len().min(200)])
            .chars()
            .map(|c| {
                if matches!(c, '\r' | '\n' | '\t') {
                    ' '
                } else {
                    c
                }
            })
            .take(120)
            .collect();
        let trimmed = preview.trim();
        if trimmed.is_empty() {
            format!("JSON decode error (HTTP {status}): {e}")
        } else {
            format!("JSON decode error (HTTP {status}): {e} ({trimmed})")
        }
    })
}

/// Strictly validates that `url` uses the `https://` scheme without whitespace
/// or control characters and returns the remainder after `https://`.
pub(crate) fn strip_https_prefix(url: &str) -> Result<&str, String> {
    url.strip_prefix("https://")
        .filter(|rest| {
            !rest.is_empty() && !rest.chars().any(|c| c.is_whitespace() || c.is_control())
        })
        .ok_or_else(|| "Refusing non-HTTPS URL".to_string())
}

/// Validates that `raw` is a clean `https://` URL (no embedded credentials,
/// whitespace/control chars, or raw `..` traversal) before passing it to the OS browser.
pub(crate) fn is_safe_external_https_url(raw: &str) -> bool {
    if raw.chars().any(char::is_control) {
        return false;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("..") || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    url::Url::parse(trimmed).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

/// Opens `raw` in the default system browser strictly after verifying it is a clean `https://` URL.
pub(crate) fn open_safe_https_url(raw: &str) -> bool {
    if !is_safe_external_https_url(raw) {
        return false;
    }
    webbrowser::open(raw.trim()).is_ok()
}

/// Strictly verifies HTTPS + SoundCloud domain ownership before attaching an
/// `Authorization: OAuth` header.
pub(crate) fn is_trusted_soundcloud_auth_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return false;
    }
    let Some(host_raw) = parsed.host_str() else {
        return false;
    };
    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    host == "api-v2.soundcloud.com"
        || host == "api.soundcloud.com"
        || host == "soundcloud.com"
        || host == "secure.soundcloud.com"
        || host.ends_with(".soundcloud.com")
        || host.ends_with(".soundcloud.cloud")
}

/// Strictly verifies HTTPS + exact `api-v2.soundcloud.com` host + allowlisted read-only
/// path before ever attaching the secondary `web_discover_token` credential.
pub(crate) fn is_allowed_web_discover_url(url: &str) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || lower.contains("%2e")
        || lower.contains("%2f")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return false;
    }
    let Some(host_raw) = parsed.host_str() else {
        return false;
    };
    if !host_raw
        .trim_end_matches('.')
        .eq_ignore_ascii_case("api-v2.soundcloud.com")
    {
        return false;
    }
    let path = parsed.path();
    path == "/me"
        || path == "/mixed-selections"
        || path == "/me/play-history/tracks"
        || path
            .strip_prefix("/system-playlists/")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
}

#[cfg(test)]
pub(crate) fn test_no_redirect_http_slot() -> Arc<OnceLock<Client>> {
    Arc::new(OnceLock::new())
}

/// Parses and returns the lowercase normalized DNS host of a clean `https://` default-port URL,
/// rejecting raw `..`, whitespace/control chars, IP literals, userinfo, and custom ports.
fn parse_https_cdn_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return None;
    }
    let url::Host::Domain(host_raw) = parsed.host()? else {
        return None;
    };
    Some(host_raw.trim_end_matches('.').to_ascii_lowercase())
}

/// Strictly validates SoundCloud artwork CDN URLs (`https://*.sndcdn.com` only, no credentials,
/// custom port, IP literals, control chars, or raw `..` traversal before parsing).
pub(crate) fn is_allowed_artwork_cdn_url(raw: &str) -> bool {
    parse_https_cdn_host(raw)
        .is_some_and(|host| host == "sndcdn.com" || host.ends_with(".sndcdn.com"))
}

/// Strictly validates SoundCloud media/HLS CDN URLs (HTTPS-only, default port 443, no IP literals,
/// no embedded credentials, no raw `..` traversal, allowlisted SoundCloud & CDN domains only).
pub(crate) fn is_allowed_media_cdn_url(raw: &str) -> bool {
    parse_https_cdn_host(raw).is_some_and(|host| {
        host == "sndcdn.com"
            || host.ends_with(".sndcdn.com")
            || host == "soundcloud.com"
            || host.ends_with(".soundcloud.com")
            || host == "soundcloud.cloud"
            || host.ends_with(".soundcloud.cloud")
            || host.ends_with(".akamaized.net")
            || host.ends_with(".cloudfront.net")
    })
}

/// Performs an HTTP GET over a redirect-disabled client while validating `initial_url` and every
/// `Location` redirect hop against `validator` BEFORE issuing any network request.
pub(crate) async fn send_verified_cdn_get(
    no_redirect_client: &Client,
    initial_url: &str,
    validator: fn(&str) -> bool,
    range_header: Option<&str>,
    if_range_header: Option<&str>,
    max_redirects: usize,
) -> Result<reqwest::Response, String> {
    let mut current = initial_url.trim().to_string();
    for hop in 0..=max_redirects {
        if !validator(&current) {
            return Err("Rejected untrusted CDN URL".to_string());
        }
        let mut req = no_redirect_client.get(&current);
        if let Some(range) = range_header {
            req = req.header(reqwest::header::RANGE, range);
        }
        if let Some(if_range) = if_range_header {
            req = req.header(reqwest::header::IF_RANGE, if_range);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("Stream request error: {}", e.without_url()))?;
        if resp.status().is_redirection() {
            if hop == max_redirects {
                return Err("Too many CDN redirects".to_string());
            }
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
            else {
                return Err(format!("Redirect HTTP {} missing Location", resp.status()));
            };
            if loc.is_empty()
                || loc.contains("..")
                || loc.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err("Rejected unsafe CDN redirect Location".to_string());
            }
            let next = reqwest::Url::parse(&current)
                .and_then(|base| base.join(loc))
                .map(|u| u.to_string())
                .map_err(|_| "Invalid redirect Location URL".to_string())?;
            if !validator(&next) {
                return Err("Rejected untrusted CDN redirect URL".to_string());
            }
            current = next;
            continue;
        }
        return Ok(resp);
    }
    Err("Too many CDN redirects".to_string())
}

pub(crate) fn append_client_id(url: &str, client_id: &str) -> String {
    if url.contains("client_id=") {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}client_id={client_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_client_id_preserves_existing_query_and_avoids_duplication() {
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/search/tracks?q=lofi", "abc"),
            "https://api-v2.soundcloud.com/search/tracks?q=lofi&client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me?client_id=xyz", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=xyz"
        );
    }

    #[test]
    fn resolve_session_host_defaults_to_motly_and_supports_self_hosted_https() {
        assert_eq!(
            resolve_session_host(Some("https://motlysuana.org")),
            "https://motlysuana.org"
        );
        assert_eq!(
            resolve_session_host(Some("https://auth.example.com/")),
            "https://auth.example.com"
        );
        assert_eq!(resolve_session_host(None), MOTLY_AUTH_API_HOST);
        assert_eq!(
            resolve_session_host(Some("http://insecure.example.com")),
            MOTLY_AUTH_API_HOST
        );
    }

    #[test]
    fn trusted_soundcloud_auth_url_rejects_http_lookalikes_and_external_hosts() {
        assert!(is_trusted_soundcloud_auth_url(
            "https://api-v2.soundcloud.com/me"
        ));
        assert!(is_trusted_soundcloud_auth_url(
            "https://api.soundcloud.com/tracks/1"
        ));
        assert!(is_trusted_soundcloud_auth_url(
            "https://soundcloud.com/motlysuana"
        ));
        assert!(is_trusted_soundcloud_auth_url(
            "https://www.soundcloud.com/artist"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://playback.sndcdn.com/key"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "http://api-v2.soundcloud.com/me"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "http://soundcloud.com/motlysuana"
        ));
        assert!(!is_trusted_soundcloud_auth_url("file:///etc/passwd"));
        assert!(!is_trusted_soundcloud_auth_url("javascript:alert(1)"));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://fakesoundcloud.com/me"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://soundcloud.com.evil.com/me"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://user:pass@api-v2.soundcloud.com/me"
        ));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://api-v2.soundcloud.com:8443/me"
        ));
        assert!(!is_trusted_soundcloud_auth_url("https://127.0.0.1/me"));
        assert!(!is_trusted_soundcloud_auth_url(
            "https://soundcloud.com/artist\n"
        ));
    }

    #[test]
    fn api_helpers_refuse_untrusted_urls_before_network_io() {
        let client = SoundCloudClient::new(None, None).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let json_err = rt
            .block_on(client.api_request_json::<serde_json::Value>(
                Method::GET,
                "https://evil.example/next_href",
            ))
            .unwrap_err();
        assert_eq!(json_err, "Refusing untrusted SoundCloud API URL");

        let empty_err = rt
            .block_on(client.api_send_empty(Method::PUT, "http://api-v2.soundcloud.com/me"))
            .unwrap_err();
        assert_eq!(empty_err, "Refusing untrusted SoundCloud API URL");
    }

    #[test]
    fn web_discover_url_allowlist_scopes_host_and_paths_strictly() {
        assert!(is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/me"
        ));
        assert!(is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/mixed-selections?limit=12&app_locale=vi"
        ));
        assert!(is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/me/play-history/tracks?limit=50&linked_partitioning=1"
        ));
        assert!(is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/system-playlists/soundcloud%3Asystem-playlists%3Apersonalized-tracks%3A%3Auser%3A123"
        ));

        // Reject public/write endpoints, wrong hosts, ports, userinfo, and traversal.
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/tracks?ids=1,2"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/users/1/track_likes/2"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/search/tracks?q=lofi"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/system-playlists/"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/system-playlists/a/b"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/system-playlists/../me"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com/system-playlists/%2e%2e%2fme"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api.soundcloud.com/me"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://evil.soundcloud.com/mixed-selections"
        ));
        assert!(!is_allowed_web_discover_url(
            "https://api-v2.soundcloud.com:8443/me"
        ));
        assert!(!is_allowed_web_discover_url(
            "http://api-v2.soundcloud.com/me"
        ));
    }

    #[test]
    fn strip_https_prefix_enforces_https_scheme_without_control_chars() {
        assert_eq!(
            strip_https_prefix("https://motlysuana.org").as_deref(),
            Ok("motlysuana.org")
        );
        assert!(strip_https_prefix("http://motlysuana.org").is_err());
        assert!(strip_https_prefix("https://").is_err());
        assert!(strip_https_prefix("https://motlysuana.org/a b").is_err());
        assert!(strip_https_prefix("https://motlysuana.org\r\n").is_err());
    }

    #[test]
    fn shared_http_client_attaches_soundcloud_headers_only_to_trusted_origins() {
        let client = SoundCloudClient::new(Some("secret-token".to_string()), None).unwrap();

        let sc_req = client
            .sc_api_request(Method::GET, "https://api-v2.soundcloud.com/me")
            .build()
            .unwrap();
        assert_eq!(
            sc_req.headers().get(ORIGIN).and_then(|v| v.to_str().ok()),
            Some(SC_BASE_URL)
        );
        assert!(sc_req.headers().get(AUTHORIZATION).is_none());

        let cdn_req = client
            .sc_api_request(
                Method::GET,
                "https://i1.sndcdn.com/artworks-123-t200x200.jpg",
            )
            .build()
            .unwrap();
        assert!(cdn_req.headers().get(ORIGIN).is_none());
        assert!(cdn_req.headers().get(REFERER).is_none());
        assert!(cdn_req.headers().get(AUTHORIZATION).is_none());
    }

    #[test]
    fn external_https_url_guard_rejects_non_https_traversal_and_credentials() {
        assert!(is_safe_external_https_url(
            "https://github.com/motly-suana/MotlySCL/releases/tag/v1.9.0"
        ));
        assert!(is_safe_external_https_url(
            "https://secure.soundcloud.com/authorize?client_id=abc"
        ));
        assert!(!is_safe_external_https_url("file:///etc/passwd"));
        assert!(!is_safe_external_https_url("http://soundcloud.com"));
        assert!(!is_safe_external_https_url(
            "https://user:pass@github.com/motly-suana/MotlySCL"
        ));
        assert!(!is_safe_external_https_url(
            "https://github.com/motly-suana/../evil"
        ));
        assert!(!is_safe_external_https_url("https://soundcloud.com/\n"));
    }

    #[test]
    fn shared_tls_config_is_singleton_and_no_redirect_client_is_lazy() {
        let a = shared_rustls_client_config();
        let b = shared_rustls_client_config();
        assert!(std::ptr::eq(a, b));
        assert_eq!(a.alpn_protocols, vec![b"http/1.1".to_vec()]);

        let client = SoundCloudClient::new(None, None).unwrap();
        assert!(
            client.no_redirect_http.get().is_none(),
            "no-redirect HTTP client must stay unallocated until first gateway/redirect-free call"
        );
        let _ = client.no_redirect_http_client();
        assert!(client.no_redirect_http.get().is_some());
    }

    #[test]
    fn bounded_prealloc_fast_rejects_oversized_content_length_and_caps_at_4mib() {
        assert_eq!(checked_bounded_prealloc(None, MAX_API_JSON_BYTES), Ok(0));
        assert_eq!(
            checked_bounded_prealloc(Some(64 * 1024), MAX_API_JSON_BYTES),
            Ok(64 * 1024)
        );
        // Valid 12 MiB payload under 16 MiB limit caps prealloc at 4 MiB.
        assert_eq!(
            checked_bounded_prealloc(Some(12 * 1024 * 1024), MAX_API_JSON_BYTES),
            Ok(MAX_BOUNDED_PREALLOC_BYTES)
        );
        // Small limit (e.g. 256 KiB waveform) respects max_bytes as upper bound.
        assert_eq!(
            checked_bounded_prealloc(Some(256 * 1024), 256 * 1024),
            Ok(256 * 1024)
        );
        // Declared Content-Length strictly above max_bytes rejects immediately.
        assert!(checked_bounded_prealloc(Some(256 * 1024 + 1), 256 * 1024).is_err());
        assert!(checked_bounded_prealloc(Some(u64::MAX), MAX_API_JSON_BYTES).is_err());
    }

    #[test]
    fn percent_encode_matches_rfc3986_for_paths_queries_and_utf8() {
        assert_eq!(percent_encode(""), "");
        assert_eq!(percent_encode("AZaz09-_.~"), "AZaz09-_.~");
        assert_eq!(percent_encode("The Weeknd"), "The%20Weeknd");
        assert_eq!(
            percent_encode("soundcloud:system-playlists:mix:1/2?a=b&c=+"),
            "soundcloud%3Asystem-playlists%3Amix%3A1%2F2%3Fa%3Db%26c%3D%2B"
        );
        assert_eq!(percent_encode("Lạc Trôi"), "L%E1%BA%A1c%20Tr%C3%B4i");
    }

    #[test]
    fn artwork_and_media_cdn_allowlists_block_ssrf_ips_ports_and_traversal() {
        // Artwork CDN allows strictly *.sndcdn.com over HTTPS:443.
        assert!(is_allowed_artwork_cdn_url(
            "https://i1.sndcdn.com/artworks-0001-t500x500.jpg"
        ));
        assert!(is_allowed_artwork_cdn_url(
            "https://a1.sndcdn.com/images/default_avatar_large.png"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "http://i1.sndcdn.com/artworks-0001-large.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "https://cf-media.akamaized.net/art.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "https://i1.sndcdn.com.evil.com/art.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "https://i1.sndcdn.com:8443/art.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "https://user:pass@i1.sndcdn.com/art.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url(
            "https://i1.sndcdn.com/a/../secret.jpg"
        ));
        assert!(!is_allowed_artwork_cdn_url("https://127.0.0.1/art.jpg"));
        assert!(!is_allowed_artwork_cdn_url("https://[::1]/art.jpg"));

        // Media CDN allows SoundCloud + Akamai + CloudFront over HTTPS:443.
        assert!(is_allowed_media_cdn_url(
            "https://cf-hls-media.sndcdn.com/playlist/seg0.m4s"
        ));
        assert!(is_allowed_media_cdn_url(
            "https://playback.media-streaming.soundcloud.cloud/xyz/playlist.m3u8"
        ));
        assert!(is_allowed_media_cdn_url(
            "https://api-v2.soundcloud.com/key/123"
        ));
        assert!(is_allowed_media_cdn_url(
            "https://sc-hls.akamaized.net/audio/seg.aac"
        ));
        assert!(is_allowed_media_cdn_url(
            "https://d12345.cloudfront.net/audio/track.mp3"
        ));
        assert!(!is_allowed_media_cdn_url(
            "https://169.254.169.254/latest/meta-data/"
        ));
        assert!(!is_allowed_media_cdn_url(
            "https://127.0.0.1/internal/key"
        ));
        assert!(!is_allowed_media_cdn_url("https://evil.example.com/key"));
        assert!(!is_allowed_media_cdn_url(
            "http://cf-media.sndcdn.com/track.mp3"
        ));
        assert!(!is_allowed_media_cdn_url(
            "https://cf-media.sndcdn.com:8443/track.mp3"
        ));
        assert!(!is_allowed_media_cdn_url(
            "https://cf-media.sndcdn.com/a/../b.mp3"
        ));
    }
}
