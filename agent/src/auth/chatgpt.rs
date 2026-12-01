//! Sign in with ChatGPT, following OpenAI's official open-source token-sharing flow:
//! OAuth 2 + PKCE S256 on a `127.0.0.1` loopback redirect, dynamic
//! client registration, ID-token validation, on-demand refresh of the rotating refresh
//! token, and revocation on sign-out. Inference goes to the public Responses API;
//! ChatGPT's private `backend-api` is never used.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::keys::SecretStore;
use crate::http::{self, Request, form_encode};
use crate::{Error, Result};

pub const ISSUER: &str = "https://auth.openai.com";
pub const RESOURCE: &str = "https://api.openai.com/v1";
pub const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
pub const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
pub const AGENT_NAME: &str = "kishi";
pub const DEFAULT_PORT: u16 = 1455;
/// Refresh when the access token expires within this many seconds.
const REFRESH_MARGIN: u64 = 300;
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

const TOKENS_KEY: &str = "chatgpt";
const CLIENTS_KEY: &str = "chatgpt-clients";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Tokens {
    pub client_id: String,
    pub id_token: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: u64,
    pub scope: String,
    pub sub: String,
    #[serde(default)]
    pub email: Option<String>,
}

/// Issued client ids per ChatGPT account (`sub`), plus the last one used.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Clients {
    by_account: std::collections::BTreeMap<String, String>,
    last: Option<String>,
    last_id_token: Option<String>,
}

pub struct ChatGpt {
    store: Arc<dyn SecretStore>,
    issuer: String,
    /// Expected `iss` in ID tokens (the real issuer even when `issuer` points at a mock).
    expected_iss: String,
    refresh_lock: Mutex<()>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn random_b64(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("system randomness");
    B64.encode(buf)
}

/// PKCE: a 64-byte verifier (86 chars) and its S256 challenge.
pub fn pkce() -> (String, String) {
    let verifier = random_b64(64);
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("system randomness");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// The per-machine `ext_agent_host_id`, generated once and kept in
/// `~/.local/share/kishi/host-id`.
pub fn host_id() -> Result<String> {
    let path = crate::paths::data_dir().join("host-id");
    if let Ok(s) = std::fs::read_to_string(&path)
        && !s.trim().is_empty()
    {
        return Ok(s.trim().to_string());
    }
    let id = format!("urn:uuid:{}", uuid_v4());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Only the first writer wins, so two sign-ins starting together agree on one id.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut f) => {
            std::io::Write::write_all(&mut f, id.as_bytes())?;
            Ok(id)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            for _ in 0..50 {
                let existing = std::fs::read_to_string(&path)?;
                if !existing.trim().is_empty() {
                    return Ok(existing.trim().to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(Error::new("couldn't read the host id"))
        }
        Err(e) => Err(e.into()),
    }
}

/// What the browser's redirect brought back.
#[derive(Debug, Default)]
pub struct Callback {
    pub code: Option<String>,
    pub state: Option<String>,
    pub client_id: Option<String>,
    pub scope: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

impl Callback {
    pub fn parse(query: &str) -> Self {
        let mut c = Self::default();
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = Some(http::form_decode(v));
            match k {
                "code" => c.code = v,
                "state" => c.state = v,
                "client_id" => c.client_id = v,
                "scope" => c.scope = v,
                "error" => c.error = v,
                "error_description" => c.error_description = v,
                _ => {}
            }
        }
        c
    }
}

/// Everything needed for one authorization attempt.
pub struct Attempt {
    pub verifier: String,
    pub state: String,
    pub nonce: String,
    pub redirect_uri: String,
    pub client_id: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Account {
    pub sub: String,
    pub email: Option<String>,
}

impl ChatGpt {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        let issuer = std::env::var("KISHI_CHATGPT_ISSUER").unwrap_or_else(|_| ISSUER.to_string());
        Self::with_issuer(store, &issuer, ISSUER)
    }

    pub fn with_issuer(store: Arc<dyn SecretStore>, issuer: &str, expected_iss: &str) -> Self {
        Self { store, issuer: issuer.trim_end_matches('/').into(), expected_iss: expected_iss.into(), refresh_lock: Mutex::new(()) }
    }

    fn authorize_url(&self) -> String {
        format!("{}/api/accounts/authorize", self.issuer)
    }
    fn token_url(&self) -> String {
        format!("{}/api/accounts/oauth/token", self.issuer)
    }

    pub fn tokens(&self) -> Option<Tokens> {
        serde_json::from_str(&self.store.get(TOKENS_KEY)?).ok()
    }
    fn save_tokens(&self, t: &Tokens) -> Result<()> {
        self.store.set(TOKENS_KEY, &serde_json::to_string(t)?)
    }
    fn clients(&self) -> Clients {
        self.store.get(CLIENTS_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn save_clients(&self, c: &Clients) -> Result<()> {
        self.store.set(CLIENTS_KEY, &serde_json::to_string(c)?)
    }

    pub fn account(&self) -> Option<Account> {
        self.tokens().map(|t| Account { sub: t.sub, email: t.email })
    }

    /// Build the authorize URL. First sign-in registers dynamically (`dynamic_agent_client`
    /// + `agent_name_hint`); later sign-ins reuse the issued client id with `id_token_hint`.
    pub fn begin(&self, port: u16) -> Result<Attempt> {
        let (verifier, challenge) = pkce();
        let state = random_b64(32);
        let nonce = random_b64(32);
        let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");
        let clients = self.clients();
        let (client_id, hint) = match (&clients.last, &clients.last_id_token) {
            (Some(c), hint) => (c.clone(), hint.clone()),
            (None, _) => (DYNAMIC_CLIENT.to_string(), None),
        };
        let mut params: Vec<(&str, String)> = vec![
            ("response_type", "code".into()),
            ("client_id", client_id.clone()),
            ("redirect_uri", redirect_uri.clone()),
            ("scope", SCOPE.into()),
            ("resource", RESOURCE.into()),
            ("state", state.clone()),
            ("nonce", nonce.clone()),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256".into()),
            ("ext_agent_host_id", host_id()?),
        ];
        if client_id == DYNAMIC_CLIENT {
            params.push(("agent_name_hint", AGENT_NAME.into()));
        }
        if let Some(h) = hint {
            params.push(("id_token_hint", h));
        }
        let query = params.iter().map(|(k, v)| format!("{k}={}", form_encode(v))).collect::<Vec<_>>().join("&");
        Ok(Attempt { verifier, state, nonce, redirect_uri, client_id, url: format!("{}?{query}", self.authorize_url()) })
    }

    /// Exchange the code, validate the ID token and store everything.
    pub fn complete(&self, attempt: &Attempt, cb: &Callback) -> Result<Account> {
        if let Some(e) = &cb.error {
            return Err(Error::new(match e.as_str() {
                "access_denied" => "Sign-in was cancelled".to_string(),
                _ => format!("Sign-in failed: {}", cb.error_description.as_deref().unwrap_or(e)),
            }));
        }
        if cb.state.as_deref() != Some(attempt.state.as_str()) {
            return Err(Error::new("Sign-in failed: the reply didn't match this sign-in (state)"));
        }
        let code = cb.code.as_deref().ok_or_else(|| Error::new("Sign-in failed: no code in the reply"))?;
        let client_id = match (&cb.client_id, attempt.client_id.as_str()) {
            (Some(issued), _) => issued.clone(),
            (None, DYNAMIC_CLIENT) => return Err(Error::new("Sign-in failed: no client id was issued")),
            (None, existing) => existing.to_string(),
        };
        let req = Request::post_form(
            self.token_url(),
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", code),
                ("code_verifier", &attempt.verifier),
                ("redirect_uri", &attempt.redirect_uri),
                ("resource", RESOURCE),
            ],
        );
        let v = match http::send(&req, None) {
            Ok(r) => r.json()?,
            Err(f) if f.error_code().as_deref() == Some("invalid_grant") => {
                return Err(Error::new("Sign-in expired before it finished; try again"));
            }
            Err(f) => return Err(Error::new(format!("Sign-in failed: {}", f.server_message().unwrap_or(f.message)))),
        };
        let id_token = v["id_token"].as_str().ok_or_else(|| Error::new("Sign-in failed: no ID token"))?;
        let claims = self.validate_id_token(id_token, &client_id, Some(&attempt.nonce))?;
        let scope = v["scope"].as_str().or(cb.scope.as_deref()).unwrap_or("").to_string();
        if !scope.split_whitespace().any(|s| s == PLAN_SCOPE) {
            return Err(Error::new("This ChatGPT account didn't allow plan use for apps (check the plan or workspace settings)"));
        }
        let tokens = Tokens {
            client_id: client_id.clone(),
            id_token: id_token.into(),
            access_token: v["access_token"].as_str().ok_or_else(|| Error::new("Sign-in failed: no access token"))?.into(),
            refresh_token: v["refresh_token"].as_str().unwrap_or("").into(),
            expires_at: now() + v["expires_in"].as_u64().unwrap_or(3600),
            scope,
            sub: claims["sub"].as_str().unwrap_or("").into(),
            email: claims["email"].as_str().map(str::to_string),
        };
        self.save_tokens(&tokens)?;
        let mut clients = self.clients();
        clients.by_account.insert(tokens.sub.clone(), client_id.clone());
        clients.last = Some(client_id);
        clients.last_id_token = Some(tokens.id_token.clone());
        self.save_clients(&clients)?;
        Ok(Account { sub: tokens.sub, email: tokens.email })
    }

    fn discovery(&self) -> Result<Value> {
        http::get_json(Request::get(format!("{}/.well-known/openid-configuration", self.issuer)))
            .map_err(|f| Error::new(format!("couldn't reach the sign-in server: {}", f.message)))
    }

    /// Verify the RS256 signature against the issuer's JWKS, then `iss`, `aud`, `exp`
    /// and `nonce`. Returns the claims.
    pub fn validate_id_token(&self, token: &str, client_id: &str, nonce: Option<&str>) -> Result<Value> {
        let bad = |why: &str| Error::new(format!("Sign-in failed: invalid ID token ({why})"));
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 3 {
            return Err(bad("format"));
        }
        let header: Value = serde_json::from_slice(&B64.decode(parts[0]).map_err(|_| bad("header"))?).map_err(|_| bad("header"))?;
        let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).map_err(|_| bad("claims"))?).map_err(|_| bad("claims"))?;
        let sig = B64.decode(parts[2]).map_err(|_| bad("signature"))?;
        if header["alg"] != "RS256" {
            return Err(bad("algorithm"));
        }
        let jwks_uri = self.discovery()?["jwks_uri"].as_str().map(str::to_string).ok_or_else(|| bad("no jwks_uri"))?;
        let jwks = http::get_json(Request::get(jwks_uri)).map_err(|f| Error::new(format!("couldn't fetch signing keys: {}", f.message)))?;
        let kid = header["kid"].as_str();
        let key = jwks["keys"]
            .as_array()
            .and_then(|ks| ks.iter().find(|k| k["kty"] == "RSA" && (kid.is_none() || k["kid"].as_str() == kid)))
            .ok_or_else(|| bad("unknown key"))?;
        let n = B64.decode(key["n"].as_str().unwrap_or("")).map_err(|_| bad("key"))?;
        let e = B64.decode(key["e"].as_str().unwrap_or("")).map_err(|_| bad("key"))?;
        let signed = format!("{}.{}", parts[0], parts[1]);
        ring::signature::RsaPublicKeyComponents { n: &n, e: &e }
            .verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &sig)
            .map_err(|_| bad("signature"))?;
        if claims["iss"].as_str() != Some(self.expected_iss.as_str()) {
            return Err(bad("issuer"));
        }
        let aud_ok = match &claims["aud"] {
            Value::String(a) => a == client_id,
            Value::Array(a) => a.iter().any(|x| x.as_str() == Some(client_id)),
            _ => false,
        };
        if !aud_ok {
            return Err(bad("audience"));
        }
        if claims["exp"].as_u64().is_none_or(|exp| exp + 60 < now()) {
            return Err(bad("expired"));
        }
        if let Some(n) = nonce
            && claims["nonce"].as_str() != Some(n)
        {
            return Err(bad("nonce"));
        }
        if claims["sub"].as_str().is_none_or(str::is_empty) {
            return Err(bad("subject"));
        }
        Ok(claims)
    }

    /// The whole browser sign-in: listen on `127.0.0.1` (1455, then other ports), open
    /// the browser, wait for the redirect, finish. `progress` gets short status lines.
    pub fn login(&self, open_url: &dyn Fn(&str) -> Result<()>, progress: &dyn Fn(&str), cancel: &AtomicBool) -> Result<Account> {
        let listener = bind_loopback()?;
        let port = listener.local_addr()?.port();
        let attempt = self.begin(port)?;
        progress("Opening the browser…");
        open_url(&attempt.url)?;
        progress("Waiting for the browser sign-in…");
        let cb = wait_for_callback(&listener, cancel, SIGN_IN_TIMEOUT)?;
        progress("Finishing sign-in…");
        self.complete(&attempt, &cb)
    }

    /// A valid access token, refreshed on demand (never in the background). Refreshes
    /// are serialized because the refresh token rotates.
    pub fn access_token(&self) -> Result<String> {
        let _g = self.refresh_lock.lock().unwrap();
        let t = self.tokens().ok_or_else(|| Error::new("ChatGPT plan: not signed in. Sign in from settings."))?;
        if t.expires_at > now() + REFRESH_MARGIN {
            return Ok(t.access_token);
        }
        crate::debug!("refreshing the ChatGPT access token");
        let req = Request::post_form(
            self.token_url(),
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &t.client_id),
                ("refresh_token", &t.refresh_token),
                ("resource", RESOURCE),
            ],
        );
        let v = match http::send(&req, None) {
            Ok(r) => r.json()?,
            Err(f) if f.error_code().as_deref() == Some("invalid_grant") || f.status == Some(401) => {
                self.store.delete(TOKENS_KEY)?;
                return Err(Error::new("ChatGPT sign-in expired. Sign in again in settings."));
            }
            Err(f) => return Err(Error::new(format!("ChatGPT: couldn't refresh the sign-in: {}", f.server_message().unwrap_or(f.message)))),
        };
        let mut next = t.clone();
        next.access_token = v["access_token"].as_str().ok_or_else(|| Error::new("ChatGPT: refresh returned no access token"))?.into();
        if let Some(r) = v["refresh_token"].as_str() {
            next.refresh_token = r.into();
        }
        next.expires_at = now() + v["expires_in"].as_u64().unwrap_or(3600);
        if let Some(s) = v["scope"].as_str() {
            next.scope = s.into();
        }
        if let Some(id) = v["id_token"].as_str() {
            next.id_token = id.into();
        }
        self.save_tokens(&next)?;
        Ok(next.access_token)
    }

    /// Revoke the refresh token and clear local tokens. Returns a note when revocation
    /// couldn't be confirmed.
    pub fn logout(&self) -> Result<Option<String>> {
        let Some(t) = self.tokens() else { return Ok(None) };
        let note = match self.revoke(&t) {
            Ok(()) => None,
            Err(e) => Some(format!(
                "Signed out here, but revocation couldn't be confirmed ({e}). You can disconnect the app in ChatGPT settings."
            )),
        };
        self.store.delete(TOKENS_KEY)?;
        Ok(note)
    }

    fn revoke(&self, t: &Tokens) -> Result<()> {
        let endpoint = self.discovery()?["revocation_endpoint"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::new("no revocation endpoint"))?;
        let req = Request::post_form(
            endpoint,
            &[("token", &t.refresh_token), ("token_type_hint", "refresh_token"), ("client_id", &t.client_id)],
        );
        // http::send retries network errors and 5xx with backoff.
        http::send(&req, None).map(|_| ()).map_err(|f| Error::new(f.server_message().unwrap_or(f.message)))
    }
}

fn bind_loopback() -> Result<TcpListener> {
    let first = std::env::var("KISHI_CHATGPT_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    for port in [first, first + 1, first + 2, first + 3, first + 4] {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
            return Ok(l);
        }
    }
    TcpListener::bind(("127.0.0.1", 0)).map_err(|e| Error::new(format!("couldn't open a local port for sign-in: {e}")))
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>Signed in</title>\
<body style=\"font:15px system-ui;background:#16171b;color:#ddd;display:grid;place-items:center;height:90vh\">\
<p>Signed in. You can close this tab.</p>";
const PAGE_FAIL: &str = "<!doctype html><meta charset=utf-8><title>Sign-in failed</title>\
<body style=\"font:15px system-ui;background:#16171b;color:#ddd;display:grid;place-items:center;height:90vh\">\
<p>Sign-in didn't finish. You can close this tab.</p>";

/// Wait for `GET /auth/callback?…` on the loopback listener. Other paths get a 404.
pub fn wait_for_callback(listener: &TcpListener, cancel: &AtomicBool, timeout: Duration) -> Result<Callback> {
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(Error::new("Sign-in was cancelled"));
        }
        if start.elapsed() > timeout {
            return Err(Error::new("Sign-in timed out"));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(cb) = handle_callback(stream)? {
                    return Ok(cb);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.into()),
        }
    }
}

fn handle_callback(stream: TcpStream) -> Result<Option<Callback>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
    }
    let target = line.split_whitespace().nth(1).unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut out = stream;
    if path != "/auth/callback" {
        let _ = out.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        return Ok(None);
    }
    let cb = Callback::parse(query);
    let page = if cb.code.is_some() { PAGE_OK } else { PAGE_FAIL };
    let _ = write!(
        out,
        "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    Ok(Some(cb))
}

#[cfg(test)]
mod tests;
