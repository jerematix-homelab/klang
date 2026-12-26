//! Signing in with the server's account (OpenID Connect) instead of the
//! Navidrome password and the gate's API key.
//!
//! A server that offers it answers `{base}/_gate/sso` with the issuer and the
//! client id. klang then signs in in the browser (Authorization Code with
//! PKCE, a public client, so two-factor and a running browser session work as
//! on the web) and sends `Authorization: Bearer <access token>` on every
//! request to the server. The gate in front of Navidrome tells it who that is.
//! The access token lives an hour and is refreshed shortly before it runs
//! out, and once more when the gate answers 401. The refresh token is new
//! after every refresh: it is stored at once, or the next start would hold a
//! dead one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::i18n::{t, Key};

/// Where the browser sends the answer: klang's own scheme on the iPhone
/// (ASWebAuthenticationSession catches it), a one-shot listener on this
/// machine elsewhere. Both are registered at the issuer.
#[cfg(target_os = "ios")]
pub const REDIRECT_URI: &str = "klang://oauth/callback";
#[cfg(not(target_os = "ios"))]
pub const REDIRECT_URI: &str = "http://127.0.0.1:53683/callback";
#[cfg_attr(any(target_os = "ios", target_os = "android"), allow(dead_code))]
const LOOPBACK: &str = "127.0.0.1:53683";

/// Whether this platform can sign in with an account: not Android (and its
/// TVs) for now, where the Navidrome password stays the only way.
pub const SUPPORTED: bool = !cfg!(target_os = "android");

/// A token this close to running out (seconds) is refreshed before it is sent.
const REFRESH_EARLY: u64 = 60;

/// What `{base}/_gate/sso` names: where to sign in, and as which app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sso {
    pub issuer: String,
    pub client_id: String,
    pub scope: String,
}

/// A signed-in account, kept in settings.json.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub issuer: String,
    pub client_id: String,
    pub token_endpoint: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds when the access token runs out.
    pub expires_at: u64,
    /// The account's name at the issuer (display name, else user name), for the settings.
    pub name: String,
}

/// A finished sign-in: the account, and the Navidrome user it is on the
/// server (`/_gate/me`), which can differ from the account's own name.
#[derive(Clone, Debug)]
pub struct SignedIn {
    pub account: Account,
    pub user: String,
}

/// Why a sign-in ended without an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Closed or cancelled by the user: nothing to report.
    Cancelled,
    Error(String),
}

impl Failure {
    fn error(why: impl std::fmt::Display) -> Self {
        Failure::Error(format!("{}: {why}", t(Key::AccountPrefix)))
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Whether a token that runs out at `expires_at` is refreshed before it is sent at `now`.
pub fn due(expires_at: u64, now: u64) -> bool {
    now + REFRESH_EARLY >= expires_at
}

/// After a 401 for the token `sent`: whether to refresh, or whether another
/// request already did (its fresh token is then used as it is).
pub fn needs_new(current: &Account, sent: &str, now: u64) -> bool {
    current.access_token == sent || due(current.expires_at, now)
}

// -- PKCE (RFC 7636) and the authorization request --------------------------

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn random_text(bytes: usize) -> Result<String, Failure> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(Failure::error)?;
    Ok(b64(&buffer))
}

/// The S256 challenge of `verifier`: base64url of its SHA-256, no padding.
pub fn pkce_challenge(verifier: &str) -> String {
    b64(&Sha256::digest(verifier.as_bytes()))
}

/// The address the browser opens to sign in.
pub fn authorize_url(endpoint: &str, client_id: &str, redirect_uri: &str, scope: &str, state: &str, challenge: &str) -> String {
    let encode = crate::api::urlencode;
    let join = if endpoint.contains('?') { '&' } else { '?' };
    format!(
        "{endpoint}{join}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        encode(client_id),
        encode(redirect_uri),
        encode(scope),
        encode(state),
        encode(challenge),
    )
}

/// What came back to the redirect URI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Callback {
    /// The issuer said no, e.g. `access_denied`: the error and its description.
    Denied(String),
    /// The answer belongs to another sign-in (or was forged).
    StateMismatch,
    /// Neither a code nor an error.
    Missing,
}

impl std::fmt::Display for Callback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Callback::Denied(why) => write!(f, "{} ({why})", t(Key::AccountDenied)),
            Callback::StateMismatch => f.write_str(t(Key::AccountStateMismatch)),
            Callback::Missing => f.write_str(t(Key::AccountNoCode)),
        }
    }
}

/// The query parameters of `url` (or of a request target like
/// `/callback?code=…`), percent-decoded.
pub fn query_pairs(url: &str) -> Vec<(String, String)> {
    let query = url.split_once('?').map_or("", |(_, query)| query);
    let query = query.split('#').next().unwrap_or_default();
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (urldecode(key), urldecode(value))
        })
        .collect()
}

fn urldecode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The authorization code from the redirect, after checking it answers the
/// sign-in that sent `state`.
pub fn parse_callback(url: &str, state: &str) -> Result<String, Callback> {
    let target = url.split('?').next().unwrap_or_default();
    if !matches!(target, "/callback" | "http://127.0.0.1:53683/callback" | "klang://oauth/callback")
        || url.contains('#') || state.is_empty() {
        return Err(Callback::StateMismatch);
    }
    let pairs = query_pairs(url);
    if ["state", "code", "error"].iter().any(|name| pairs.iter().filter(|(k, _)| k == name).count() > 1) {
        return Err(Callback::StateMismatch);
    }
    let get = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    if get("state") != Some(state) {
        return Err(Callback::StateMismatch);
    }
    if let Some(error) = get("error") {
        let description = get("error_description").unwrap_or_default();
        let why = if description.is_empty() { error.to_owned() } else { format!("{error}: {description}") };
        return Err(Callback::Denied(why));
    }
    match get("code") {
        Some(code) if !code.is_empty() => Ok(code.to_owned()),
        _ => Err(Callback::Missing),
    }
}

// -- HTTP: discovery, tokens, who am I ----------------------------------------

fn http() -> reqwest::blocking::Client {
    crate::api::http_builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(8))
        .user_agent("klang/0.1")
        .build()
        .unwrap_or_default()
}

/// Normalize the address once for discovery, the browser and the API.
pub fn server(input: &str) -> Option<String> {
    let input = input.trim();
    let raw = if input.contains("://") { input.to_owned() } else { format!("https://{input}") };
    let url = reqwest::Url::parse(&raw).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
        || url.query().is_some() || url.fragment().is_some() || !url.host_str()?.contains('.') {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

/// Whether the server offers account login: `{base}/_gate/sso` answers with
/// the issuer and the client id. Anything else (404, an HTML page, a
/// timeout) means no.
pub fn probe(base: &str, app_key: &str) -> Option<Sso> {
    let url = format!("{}/_gate/sso", base.trim().trim_end_matches('/'));
    let response = crate::api::with_app_key(http().get(url), app_key).timeout(Duration::from_secs(6)).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: Value = response.json().ok()?;
    let field = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    let sso = Sso {
        issuer: field("issuer").trim_end_matches('/').to_owned(),
        client_id: field("client_id"),
        scope: field("scope"),
    };
    let scope = if sso.scope.is_empty() { "openid profile groups offline_access".to_owned() } else { sso.scope.clone() };
    let issuer = server(&sso.issuer)?;
    // Only the two home music hosts may receive a Pforte music token.
    if reqwest::Url::parse(&issuer).ok()?.host_str() == Some("auth.laudinger.de")
        && !matches!(base, "https://music.home.laudinger.de" | "https://music.k3s.home.laudinger.de") {
        return None;
    }
    (!sso.client_id.is_empty() && scope.split_whitespace().any(|s| s == "openid")).then_some(Sso { issuer, scope, ..sso })
}

struct Endpoints {
    authorization: String,
    token: String,
}

/// The issuer's sign-in and token addresses, from its discovery document.
fn endpoints(http: &reqwest::blocking::Client, issuer: &str) -> Result<Endpoints, Failure> {
    let url = format!("{issuer}/.well-known/openid-configuration");
    let response = http.get(url).send().map_err(Failure::error)?;
    if !response.status().is_success() {
        return Err(Failure::error(format!("openid-configuration: HTTP {}", response.status())));
    }
    let value: Value = response.json().map_err(Failure::error)?;
    let field = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
    // The document has to be the issuer's own, not one it was swapped for.
    if field("issuer").trim_end_matches('/') != issuer {
        return Err(Failure::error(format!("openid-configuration names issuer {:?}", field("issuer"))));
    }
    let endpoints = Endpoints { authorization: field("authorization_endpoint"), token: field("token_endpoint") };
    let origin = reqwest::Url::parse(issuer).map_err(Failure::error)?.origin();
    if ![&endpoints.authorization, &endpoints.token].iter().all(|endpoint| {
        reqwest::Url::parse(endpoint).is_ok_and(|url| url.origin() == origin && url.username().is_empty()
            && url.password().is_none() && url.fragment().is_none())
    }) {
        return Err(Failure::error("openid-configuration without authorization/token endpoint"));
    }
    Ok(endpoints)
}

/// What the token endpoint answered.
#[derive(Clone, Debug, Default)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
    pub id_token: String,
}

/// Why the token endpoint gave none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenError {
    /// The grant is no good (`invalid_grant`, a 400 or 401): sign in again.
    Rejected(String),
    /// No answer, or the issuer is down: keep the tokens, try later.
    Unreachable(String),
}

/// The claims of a JWT, unverified: only for names and the expiry, which the
/// token endpoint just handed over TLS.
pub fn jwt_claims(token: &str) -> Value {
    token
        .split('.')
        .nth(1)
        .and_then(|payload| base64::engine::general_purpose::URL_SAFE_NO_PAD_INDIFFERENT.decode(payload).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

/// POST a form to the token endpoint.
fn token_request(http: &reqwest::blocking::Client, endpoint: &str, form: &[(&str, &str)]) -> Result<Tokens, TokenError> {
    let body: Vec<String> = form
        .iter()
        .map(|(key, value)| format!("{}={}", crate::api::urlencode(key), crate::api::urlencode(value)))
        .collect();
    let response = http
        .post(endpoint)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(body.join("&"))
        .send()
        .map_err(|error| TokenError::Unreachable(error.to_string()))?;
    let status = response.status();
    let value: Value = response.json().unwrap_or(Value::Null);
    let field = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
    if !status.is_success() {
        let why = [field("error"), field("error_description")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ");
        let why = if why.is_empty() { format!("HTTP {status}") } else { format!("HTTP {status} {why}") };
        return Err(if matches!(status.as_u16(), 400 | 401) { TokenError::Rejected(why) } else { TokenError::Unreachable(why) });
    }
    let access_token = field("access_token");
    if access_token.is_empty() {
        return Err(TokenError::Unreachable("token endpoint answered without access_token".into()));
    }
    let lifetime = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .or_else(|| jwt_claims(&access_token).get("exp").and_then(Value::as_u64).map(|exp| exp.saturating_sub(now())))
        .unwrap_or(3600);
    Ok(Tokens { refresh_token: field("refresh_token"), expires_at: now() + lifetime, id_token: field("id_token"), access_token })
}

/// The name to show for the account: its display name, else its user name.
fn account_name(tokens: &Tokens) -> String {
    let id = jwt_claims(&tokens.id_token);
    let access = jwt_claims(&tokens.access_token);
    let claim = |value: &Value, name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    [claim(&id, "name"), claim(&access, "preferred_username"), claim(&id, "preferred_username")]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

/// The Navidrome user the server maps this account to: `{base}/_gate/me`.
pub fn me(http: &reqwest::blocking::Client, base: &str, app_key: &str, token: &str) -> Result<String, String> {
    let url = format!("{}/_gate/me", base.trim().trim_end_matches('/'));
    let response = crate::api::with_app_key(http.get(url), app_key).bearer_auth(token).send().map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("_gate/me: HTTP {}", response.status()));
    }
    let value: Value = response.json().map_err(|error| format!("_gate/me: {error}"))?;
    let user = value.get("user").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    if user.is_empty() {
        return Err("_gate/me: no user".into());
    }
    Ok(user)
}

/// The whole sign-in against the server at `base`, blocking: the browser
/// opens, and this returns once it came back (or gave up after 5 minutes).
pub fn sign_in(base: &str, app_key: &str) -> Result<SignedIn, Failure> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let http = http();
    let sso = probe(base, app_key).ok_or_else(|| Failure::error(t(Key::AccountUnavailable)))?;
    let endpoints = endpoints(&http, &sso.issuer)?;
    let (verifier, state) = (random_text(32)?, random_text(16)?);
    let url = authorize_url(&endpoints.authorization, &sso.client_id, REDIRECT_URI, &sso.scope, &state, &pkce_challenge(&verifier));
    let answer = browser::authorize(&url, generation)?;
    #[cfg(target_os = "ios")]
    if answer.split('?').next() != Some(REDIRECT_URI) { return Err(Failure::error("OIDC callback")); }
    let code = parse_callback(&answer, &state).map_err(Failure::error)?;
    let tokens = token_request(
        &http,
        &endpoints.token,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", &sso.client_id),
            ("code_verifier", &verifier),
        ],
    )
    .map_err(|error| Failure::error(match error {
        TokenError::Rejected(why) | TokenError::Unreachable(why) => why,
    }))?;
    let user = me(&http, base, app_key, &tokens.access_token).map_err(Failure::error)?;
    Ok(SignedIn {
        account: Account {
            name: account_name(&tokens),
            issuer: sso.issuer,
            client_id: sso.client_id,
            token_endpoint: endpoints.token,
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            expires_at: tokens.expires_at,
        },
        user,
    })
}

/// Counts sign-ins; a waiting one gives up when it is no longer the latest.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Stop waiting for the browser.
pub fn cancel() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

fn cancelled(generation: u64) -> bool {
    GENERATION.load(Ordering::SeqCst) != generation
}

// -- The tokens while signed in -----------------------------------------------

type Persist = Box<dyn Fn(Option<&Account>) + Send + Sync>;

/// The account's tokens, shared by every request thread of a login. One
/// refresh at a time; a rotated refresh token is handed to `persist` at once.
#[derive(Default)]
pub struct Session {
    account: Mutex<Option<Account>>,
    refreshing: Mutex<()>,
    /// The refresh token was turned down: the app goes back to the login.
    expired: AtomicBool,
    persist: Option<Persist>,
}

impl Session {
    pub fn new(account: Option<Account>) -> Self {
        Self { account: Mutex::new(account), ..Default::default() }
    }

    /// Store every change of the tokens made here (refreshes, a refused refresh).
    pub fn persisting(mut self, persist: impl Fn(Option<&Account>) + Send + Sync + 'static) -> Self {
        self.persist = Some(Box::new(persist));
        self
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Option<Account>> {
        self.account.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn account(&self) -> Option<Account> {
        self.lock().clone()
    }

    pub fn active(&self) -> bool {
        self.lock().is_some()
    }

    /// A new sign-in, or a sign-out (`None`). The caller saves the settings.
    pub fn set(&self, account: Option<Account>) {
        *self.lock() = account;
        self.expired.store(false, Ordering::SeqCst);
    }

    /// Whether the account was dropped because the server refused its refresh
    /// token since last asked.
    pub fn take_expired(&self) -> bool {
        self.expired.swap(false, Ordering::SeqCst)
    }

    /// The access token to send now, refreshed first when it runs out within
    /// a minute; None without an account.
    pub fn token(&self, http: &reqwest::blocking::Client) -> Option<String> {
        let (token, expires_at) = self.lock().as_ref().map(|account| (account.access_token.clone(), account.expires_at))?;
        if !due(expires_at, now()) {
            return Some(token);
        }
        // Unreachable issuer: the old token still goes, the gate decides.
        self.refresh_after(http, &token).or_else(|| self.active().then_some(token))
    }

    /// The gate turned `sent` down (or it ran out): a fresh token, refreshed
    /// here unless another request did so meanwhile. None when there is none:
    /// no account, the issuer unreachable, or the refresh refused (then the
    /// account is dropped and `take_expired` says so).
    pub fn refresh_after(&self, http: &reqwest::blocking::Client, sent: &str) -> Option<String> {
        let _one = self.refreshing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = self.account()?;
        if !needs_new(&current, sent, now()) {
            return Some(current.access_token);
        }
        let form = [("grant_type", "refresh_token"), ("refresh_token", current.refresh_token.as_str()), ("client_id", current.client_id.as_str())];
        let result = token_request(http, &current.token_endpoint, &form);
        let mut slot = self.lock();
        if slot.as_ref().map(|a| &a.access_token) != Some(&current.access_token) { return None; }
        match result {
            Ok(tokens) => {
                let name = account_name(&tokens);
                let next = Account {
                    // Rotated: the old refresh token is dead from now on.
                    refresh_token: if tokens.refresh_token.is_empty() { current.refresh_token.clone() } else { tokens.refresh_token },
                    access_token: tokens.access_token,
                    expires_at: tokens.expires_at,
                    name: if name.is_empty() { current.name.clone() } else { name },
                    ..current
                };
                *slot = Some(next.clone());
                if let Some(persist) = &self.persist {
                    persist(Some(&next));
                }
                Some(next.access_token)
            }
            Err(TokenError::Rejected(_)) => {
                *slot = None;
                self.expired.store(true, Ordering::SeqCst);
                if let Some(persist) = &self.persist {
                    persist(None);
                }
                None
            }
            Err(TokenError::Unreachable(_)) => None,
        }
    }
}

// -- The browser ----------------------------------------------------------------

/// Desktop: the system browser, and a one-shot listener on 127.0.0.1 for
/// its answer.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod browser {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    /// Open `url` in the browser and wait for the redirect; the URL it came back to.
    pub fn authorize(url: &str, generation: u64) -> Result<String, Failure> {
        authorize_with(url, generation, open)
    }

    /// `authorize` with the browser opened by `open` (a test plays the browser).
    pub(super) fn authorize_with(url: &str, generation: u64, open: impl FnOnce(&str) -> std::io::Result<()>) -> Result<String, Failure> {
        // A sign-in still waiting gives up within a tenth of a second (it is
        // no longer the latest) and frees the port.
        let started = Instant::now();
        let listener = loop {
            match TcpListener::bind(LOOPBACK) {
                Ok(listener) => break listener,
                Err(_) if started.elapsed() < Duration::from_secs(2) => std::thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(Failure::error(format!("{LOOPBACK}: {error}"))),
            }
        };
        listener.set_nonblocking(true).map_err(Failure::error)?;
        open(url).map_err(Failure::error)?;
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if cancelled(generation) {
                return Err(Failure::Cancelled);
            }
            if Instant::now() > deadline {
                return Err(Failure::error(t(Key::AccountTimeout)));
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Some(target) = answer(stream) {
                        return Ok(format!("http://{LOOPBACK}{target}"));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(Failure::error(error)),
            }
        }
    }

    /// Read one request; for `/callback` answer with a short page and hand
    /// back its target, anything else (a favicon) gets a 404.
    fn answer(mut stream: TcpStream) -> Option<String> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut head = Vec::new();
        let mut buffer = [0u8; 2048];
        while !head.windows(4).any(|window| window == b"\r\n\r\n") && head.len() < 16 * 1024 {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => head.extend_from_slice(&buffer[..count]),
            }
        }
        let head = String::from_utf8_lossy(&head);
        let target = head.lines().next()?.split_whitespace().nth(1)?.to_owned();
        if !target.starts_with("/callback") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return None;
        }
        let failed = query_pairs(&target).iter().any(|(key, _)| key == "error");
        let words = if failed { t(Key::BrowserFailed) } else { t(Key::BrowserDone) };
        let page = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>klang</title></head>\
             <body style=\"background:#111;color:#eee;font:17px -apple-system,system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:90vh\">\
             <p>{words}</p></body></html>"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = stream.flush();
        Some(target)
    }

    fn open(url: &str) -> std::io::Result<()> {
        #[cfg(target_os = "macos")]
        let mut command = std::process::Command::new("open");
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("rundll32");
            command.arg("url.dll,FileProtocolHandler");
            command
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let mut command = std::process::Command::new("xdg-open");
        let status = command.arg(url).status()?;
        if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("browser: {status}"))) }
    }
}

/// Android: not yet; the button is hidden there.
#[cfg(target_os = "android")]
mod browser {
    use super::*;

    pub fn authorize(_url: &str, _generation: u64) -> Result<String, Failure> {
        Err(Failure::error(t(Key::AccountUnavailable)))
    }
}

/// iPhone: ASWebAuthenticationSession, which shows the sign-in in a sheet
/// with Safari's cookies (a running session is reused) and catches the
/// `klang://` redirect itself.
#[cfg(target_os = "ios")]
mod browser {
    use super::*;
    use std::ffi::c_void;
    use std::sync::mpsc::{channel, RecvTimeoutError, Sender};

    use block2::RcBlock;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, NSObject};
    use objc2::{class, define_class, msg_send, ClassType};

    #[link(name = "AuthenticationServices", kind = "framework")]
    unsafe extern "C" {
        static ASWebAuthenticationSessionErrorDomain: &'static AnyObject;
    }

    unsafe extern "C" {
        static _dispatch_main_q: u8;
        fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
    }

    define_class!(
        /// Tells the sign-in sheet which window to show over: klang's.
        #[unsafe(super(NSObject))]
        #[name = "KlangSignInAnchor"]
        struct Anchor;

        impl Anchor {
            #[unsafe(method(presentationAnchorForWebAuthenticationSession:))]
            fn anchor(&self, _session: *mut AnyObject) -> *mut AnyObject {
                unsafe { key_window() }
            }
        }
    );

    /// The session and its anchor, held until the next sign-in: the session
    /// is cancelled when nobody keeps it, and it keeps its anchor only weakly.
    struct Keep(#[allow(dead_code)] Retained<AnyObject>, #[allow(dead_code)] Retained<AnyObject>);
    // Only touched on the main thread; the Mutex is for the static.
    unsafe impl Send for Keep {}
    static KEEP: Mutex<Option<Keep>> = Mutex::new(None);

    type Reply = Sender<Result<String, Failure>>;

    struct Job {
        url: String,
        reply: Reply,
    }

    pub fn authorize(url: &str, generation: u64) -> Result<String, Failure> {
        let (reply, answer) = channel();
        let job = Box::into_raw(Box::new(Job { url: url.to_owned(), reply }));
        // UIKit wants the sheet started on the main thread.
        unsafe { dispatch_async_f(std::ptr::addr_of!(_dispatch_main_q) as *const c_void, job as *mut c_void, start_on_main) };
        loop {
            match answer.recv_timeout(Duration::from_millis(250)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) if cancelled(generation) => return Err(Failure::Cancelled),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Failure::Cancelled),
            }
        }
    }

    extern "C" fn start_on_main(context: *mut c_void) {
        let job = unsafe { Box::from_raw(context as *mut Job) };
        if let Err(failure) = unsafe { start(&job.url, job.reply.clone()) } {
            let _ = job.reply.send(Err(failure));
        }
    }

    unsafe fn start(url: &str, reply: Reply) -> Result<(), Failure> {
        let ns_url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: &*ns_string(url)];
        if ns_url.is_null() {
            return Err(Failure::error(format!("bad URL {url}")));
        }
        let handler = RcBlock::new(move |callback: *mut AnyObject, error: *mut AnyObject| {
            let result = if !callback.is_null() {
                let text: *mut AnyObject = msg_send![callback, absoluteString];
                Ok(rust_string(text))
            } else if error.is_null() {
                Err(Failure::Cancelled)
            } else {
                let domain: *mut AnyObject = msg_send![error, domain];
                let ours: Bool = if domain.is_null() { Bool::NO } else { msg_send![domain, isEqualToString: ASWebAuthenticationSessionErrorDomain] };
                let code: isize = msg_send![error, code];
                // ASWebAuthenticationSessionErrorCodeCanceledLogin: the sheet was closed.
                if ours.as_bool() && code == 1 {
                    Err(Failure::Cancelled)
                } else {
                    let words: *mut AnyObject = msg_send![error, localizedDescription];
                    Err(Failure::error(rust_string(words)))
                }
            };
            let _ = reply.send(result);
        });
        let allocated: Allocated<AnyObject> = msg_send![class!(ASWebAuthenticationSession), alloc];
        let session: Option<Retained<AnyObject>> =
            msg_send![allocated, initWithURL: ns_url, callbackURLScheme: &*ns_string("klang"), completionHandler: &*handler];
        let session = session.ok_or_else(|| Failure::error("ASWebAuthenticationSession"))?;
        let anchor: Retained<AnyObject> = msg_send![anchor_class(), new];
        let _: () = msg_send![&*session, setPresentationContextProvider: &*anchor];
        // Safari's cookies: an open Authelia session signs in without asking again.
        let _: () = msg_send![&*session, setPrefersEphemeralWebBrowserSession: Bool::NO];
        let started: Bool = msg_send![&*session, start];
        *KEEP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Keep(session, anchor));
        if !started.as_bool() {
            return Err(Failure::error("ASWebAuthenticationSession did not start"));
        }
        Ok(())
    }

    /// The anchor's class, declared as the provider protocol's at first use.
    fn anchor_class() -> &'static AnyClass {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let class = Anchor::class();
        ONCE.call_once(|| {
            if let Some(protocol) = AnyProtocol::get(c"ASWebAuthenticationPresentationContextProviding") {
                unsafe { objc2::ffi::class_addProtocol(class as *const AnyClass as *mut AnyClass, protocol) };
            }
        });
        class
    }

    /// klang's window: the key window of the first window scene.
    unsafe fn key_window() -> *mut AnyObject {
        let application: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let scenes: *mut AnyObject = msg_send![application, connectedScenes];
        let scenes: *mut AnyObject = msg_send![scenes, allObjects];
        let count: usize = msg_send![scenes, count];
        for index in 0..count {
            let scene: *mut AnyObject = msg_send![scenes, objectAtIndex: index];
            let windowed: Bool = msg_send![scene, isKindOfClass: class!(UIWindowScene)];
            if !windowed.as_bool() {
                continue;
            }
            let key: *mut AnyObject = msg_send![scene, keyWindow];
            if !key.is_null() {
                return key;
            }
            let windows: *mut AnyObject = msg_send![scene, windows];
            let first: *mut AnyObject = msg_send![windows, firstObject];
            if !first.is_null() {
                return first;
            }
        }
        msg_send![application, keyWindow]
    }

    fn ns_string(text: &str) -> Retained<AnyObject> {
        let c = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    fn rust_string(text: *mut AnyObject) -> String {
        if text.is_null() {
            return String::new();
        }
        unsafe {
            let utf8: *const std::ffi::c_char = msg_send![text, UTF8String];
            if utf8.is_null() { String::new() } else { std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc_7636() {
        // Appendix B: the verifier from these 32 octets, and its S256 challenge.
        let octets = [
            116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212, 37, 77, 105, 214, 191, 240, 91,
            88, 5, 88, 83, 132, 141, 121,
        ];
        let verifier = b64(&octets);
        assert_eq!(verifier, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(pkce_challenge(&verifier), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        // Fresh ones: 43 URL-safe characters, never the same twice.
        let (a, b) = (random_text(32).unwrap(), random_text(32).unwrap());
        assert_eq!(a.len(), 43);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(a, b);
    }

    #[test]
    fn authorize_url_carries_everything() {
        let url = authorize_url(
            "https://auth.laudinger.de/api/oidc/authorization",
            "klang",
            "http://127.0.0.1:53683/callback",
            "openid profile groups offline_access",
            "st/te",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        );
        assert!(url.starts_with("https://auth.laudinger.de/api/oidc/authorization?response_type=code&"));
        let pairs = query_pairs(&url);
        let get = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
        assert_eq!(get("client_id"), Some("klang"));
        assert_eq!(get("redirect_uri"), Some("http://127.0.0.1:53683/callback"));
        assert_eq!(get("scope"), Some("openid profile groups offline_access"));
        assert_eq!(get("state"), Some("st/te"));
        assert_eq!(get("code_challenge"), Some("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A53683%2Fcallback"));
        assert!(url.contains("scope=openid%20profile%20groups%20offline_access"));
        // An endpoint that has a query already gets the rest appended.
        assert!(authorize_url("https://x/auth?tenant=a", "c", "r", "s", "t", "h").starts_with("https://x/auth?tenant=a&response_type=code"));
    }

    #[test]
    fn callback_is_checked() {
        for bad in ["klang://other/callback?state=s&code=a", "/callback?state=s&code=a&code=b", "/callback?state=s&state=x&code=a"] {
            assert!(parse_callback(bad, "s").is_err());
        }
        assert_eq!(parse_callback("http://127.0.0.1:53683/callback?code=abc%2B1&state=xyz", "xyz"), Ok("abc+1".into()));
        assert_eq!(parse_callback("klang://oauth/callback?state=xyz&code=c0de&iss=https%3A%2F%2Fauth", "xyz"), Ok("c0de".into()));
        assert_eq!(parse_callback("/callback?code=abc&state=other", "xyz"), Err(Callback::StateMismatch));
        assert_eq!(parse_callback("/callback?code=abc", "xyz"), Err(Callback::StateMismatch));
        assert_eq!(
            parse_callback("/callback?error=access_denied&error_description=The+resource+owner+denied&state=xyz", "xyz"),
            Err(Callback::Denied("access_denied: The resource owner denied".into()))
        );
        assert_eq!(parse_callback("/callback?error=access_denied&state=xyz", "xyz"), Err(Callback::Denied("access_denied".into())));
        assert_eq!(parse_callback("/callback?state=xyz", "xyz"), Err(Callback::Missing));
        assert_eq!(urldecode("a%20b%zz%2"), "a b%zz%2");
    }

    #[test]
    fn normalize_server() {
        assert_eq!(server(" Music.Example.Org/ ").as_deref(), Some("https://music.example.org"));
        assert!(server("http://music.example.org").is_none());
        assert!(server("https://user@music.example.org").is_none());
    }

    #[test]
    #[ignore = "requires live music gate"]
    fn live_discovery() {
        let sso = probe("https://music.home.laudinger.de", &std::env::var("KLANG_APP_KEY").unwrap_or_default()).unwrap();
        let http = http();
        let ep = endpoints(&http, &sso.issuer).unwrap();
        let url = authorize_url(&ep.authorization, &sso.client_id, "klang://oauth/callback", &sso.scope,
            &random_text(16).unwrap(), &pkce_challenge(&random_text(32).unwrap()));
        assert!(http.get(url).send().unwrap().status().is_redirection());
    }

    #[test]
    fn refresh_decisions() {
        let now = 1_000_000;
        // A minute before it runs out it is refreshed, not before.
        assert!(!due(now + 61, now));
        assert!(due(now + 60, now));
        assert!(due(now - 5, now));
        let account = Account { access_token: "new".into(), expires_at: now + 3600, ..Default::default() };
        // The gate refused the token still current: refresh.
        assert!(needs_new(&account, "new", now));
        // Another request refreshed meanwhile: use its token, no second refresh.
        assert!(!needs_new(&account, "old", now));
        // ... unless that one runs out too.
        assert!(needs_new(&Account { expires_at: now + 10, ..account.clone() }, "old", now));
    }

    /// The loopback listener with a stand-in browser (no real one opens).
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    #[test]
    fn loopback_takes_the_redirect() {
        use std::io::{Read, Write};
        crate::i18n::TEST_LANG.with(|lang| lang.set(Some(crate::i18n::Lang::De)));
        let get = |path: &str| -> String {
            let mut stream = std::net::TcpStream::connect(LOOPBACK).unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        };
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let browser = std::sync::Mutex::new(None);
        let answer = browser::authorize_with("https://auth.example/authorize?x=1", generation, |url| {
            assert_eq!(url, "https://auth.example/authorize?x=1");
            *browser.lock().unwrap() = Some(std::thread::spawn(move || {
                let favicon = get("/favicon.ico");
                let page = get("/callback?code=c0de&state=s1");
                (favicon, page)
            }));
            Ok(())
        })
        .unwrap();
        assert_eq!(answer, "http://127.0.0.1:53683/callback?code=c0de&state=s1");
        assert_eq!(parse_callback(&answer, "s1"), Ok("c0de".into()));
        let (favicon, page) = browser.lock().unwrap().take().unwrap().join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("Angemeldet. Zurück zu klang."), "{page}");

        // Cancelled while waiting: gives up and frees the port at once.
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let canceller = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancel();
        });
        assert_eq!(browser::authorize_with("https://auth.example/a", generation, |_| Ok(())), Err(Failure::Cancelled));
        canceller.join().unwrap();
        std::net::TcpListener::bind(LOOPBACK).expect("port free again");
    }

    #[test]
    fn jwt_names() {
        let part = |value: Value| b64(value.to_string().as_bytes());
        let access = format!("h.{}.s", part(serde_json::json!({ "preferred_username": "jerematix", "exp": now() + 3600 })));
        let id = format!("h.{}.s", part(serde_json::json!({ "name": "Jeremy" })));
        assert_eq!(jwt_claims(&access)["preferred_username"], "jerematix");
        assert_eq!(account_name(&Tokens { access_token: access.clone(), id_token: id, ..Default::default() }), "Jeremy");
        assert_eq!(account_name(&Tokens { access_token: access, ..Default::default() }), "jerematix");
        assert_eq!(jwt_claims("not a jwt"), Value::Null);
    }
}
