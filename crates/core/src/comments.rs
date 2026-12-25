//! Comments for mods: Supabase (Postgres + Auth + RLS) REST client, topic keys and pure helpers.
//!
//! The desktop app talks to Supabase directly over HTTPS:
//!   * Auth (GoTrue): `/auth/v1/signup`, `/auth/v1/token`, `/auth/v1/logout`, `/auth/v1/user`,
//!     `/auth/v1/factors...` (TOTP enroll/challenge/verify) and the `comments-signin` Edge Function
//!     for username sign-in.
//!   * PostgREST: `/rest/v1/profiles`, `/rest/v1/comments`, `/rest/v1/reports`.
//!
//! Only the project URL and the publishable/anon key are configured (see [`CommentsConfig`]); the
//! service_role key is never shipped. Access and refresh tokens are stored by the shell in the OS
//! credential vault, not here.
//!
//! Topic keys are versioned and source-qualified, derived from `CatalogMod.key` semantics:
//!   * official -> `v1/official/<entry-id>`
//!   * registry -> `v1/registry/<source>/<entry-id>`
//!   * github   -> `v1/github/<owner>/<repo>`
//! Each segment is percent-encoded (RFC 3986 unreserved bytes kept, everything else `%XX`). Topics
//! carry no build or mod version: one thread per mod, per source.

use std::fmt::{self, Write as _};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Longest comment body, in Unicode scalar values (matches the SQL check).
pub const MAX_BODY_CHARS: usize = 2000;
/// Longest report note, in Unicode scalar values.
pub const MAX_REPORT_NOTE_CHARS: usize = 1000;
/// Default page size for comment lists.
pub const PAGE_DEFAULT: usize = 30;
/// Largest accepted page size (the query asks for one extra row to detect a next page).
pub const PAGE_MAX: usize = 100;

/// Comment topic key version.
pub const TOPIC_VERSION: &str = "v1";
/// File in aVIary's data home holding the non-secret Supabase project URL and anon key.
pub const CONFIG_FILE: &str = "comments.json";
/// Build/runtime environment names for the same values (see docs/comments-setup.md).
pub const ENV_URL: &str = "AVIARY_SUPABASE_URL";
pub const ENV_KEY: &str = "AVIARY_SUPABASE_ANON_KEY";

/// The columns the UI needs from a comment, with the author's public username embedded.
const COMMENT_SELECT: &str =
    "id,topic,author_id,body,created_at,edited_at,author:profiles!comments_author_id_fkey(username)";

type CResult<T> = std::result::Result<T, CommentsError>;

/// Comments failures, with a `kind` the UI can turn into one plain sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommentsError {
    NotConfigured(String),
    Auth(String),
    MfaRequired(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    RateLimited(String),
    Invalid(String),
    Network(String),
    Other(String),
}

impl CommentsError {
    pub fn kind(&self) -> &'static str {
        match self {
            CommentsError::NotConfigured(_) => "comments_not_configured",
            CommentsError::Auth(_) => "auth",
            CommentsError::MfaRequired(_) => "mfa_required",
            CommentsError::Forbidden(_) => "forbidden",
            CommentsError::NotFound(_) => "not_found",
            CommentsError::Conflict(_) => "conflict",
            CommentsError::RateLimited(_) => "rate_limited",
            CommentsError::Invalid(_) => "invalid",
            CommentsError::Network(_) => "network",
            CommentsError::Other(_) => "other",
        }
    }

    fn message(&self) -> &str {
        match self {
            CommentsError::NotConfigured(m)
            | CommentsError::Auth(m)
            | CommentsError::MfaRequired(m)
            | CommentsError::Forbidden(m)
            | CommentsError::NotFound(m)
            | CommentsError::Conflict(m)
            | CommentsError::RateLimited(m)
            | CommentsError::Invalid(m)
            | CommentsError::Network(m)
            | CommentsError::Other(m) => m,
        }
    }
}

impl fmt::Display for CommentsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for CommentsError {}

/// Non-secret Supabase client configuration: project URL and publishable/anon key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommentsConfig {
    pub url: String,
    pub anon_key: String,
}

impl CommentsConfig {
    /// Loads `<data home>/comments.json`, then `AVIARY_SUPABASE_URL` / `AVIARY_SUPABASE_ANON_KEY`
    /// (runtime environment, then values baked in at build time).
    pub fn load(home: &Path) -> CResult<Self> {
        let path = home.join(CONFIG_FILE);
        if path.exists() {
            let text = std::fs::read_to_string(&path)
                .map_err(|e| CommentsError::Other(format!("reading {}: {e}", path.display())))?;
            let cfg: CommentsConfig = serde_json::from_str(&text)
                .map_err(|e| CommentsError::Other(format!("{}: {e}", path.display())))?;
            return cfg.validate();
        }
        let url = std::env::var(ENV_URL)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| option_env!("AVIARY_SUPABASE_URL").map(String::from));
        let anon_key = std::env::var(ENV_KEY)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| option_env!("AVIARY_SUPABASE_ANON_KEY").map(String::from));
        match (url, anon_key) {
            (Some(url), Some(anon_key)) => CommentsConfig { url, anon_key }.validate(),
            _ => Err(CommentsError::NotConfigured(
                "comments are not set up: add the Supabase project URL and anon key to \
                 comments.json (see docs/comments-setup.md)"
                    .into(),
            )),
        }
    }

    /// Checks the URL is a bare HTTPS Supabase origin and the key is present. Never logs the key.
    pub fn validate(self) -> CResult<Self> {
        let url = validate_project_url(&self.url)?;
        let anon_key = self.anon_key.trim().to_string();
        if anon_key.is_empty()
            || anon_key.len() > 1000
            || anon_key.chars().any(char::is_whitespace)
        {
            return Err(CommentsError::NotConfigured(
                "the comments anon key is missing or malformed".into(),
            ));
        }
        Ok(CommentsConfig { url, anon_key })
    }

    fn auth_url(&self, path: &str) -> String {
        format!("{}/auth/v1{path}", self.url)
    }

    fn rest_url(&self, path: &str) -> String {
        format!("{}/rest/v1{path}", self.url)
    }

    fn functions_url(&self, name: &str) -> String {
        format!("{}/functions/v1/{name}", self.url)
    }
}

/// Checks a configured project URL strictly: HTTPS only, a Supabase host (`<label>.supabase.co`),
/// no userinfo, port, query, fragment or path, and no whitespace or control characters. Returns the
/// canonical `https://<host>` origin.
fn validate_project_url(raw: &str) -> CResult<String> {
    fn bad() -> CommentsError {
        CommentsError::NotConfigured(
            "the comments project URL must look like https://<ref>.supabase.co".into(),
        )
    }
    if raw.is_empty()
        || raw.len() > 200
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(bad());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| bad())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.path().is_empty() || url.path() == "/")
    {
        return Err(bad());
    }
    // `Url::port()` hides an explicit default port (:443), so inspect the raw authority too.
    let authority = raw
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err(bad());
    }
    let host = url.host_str().ok_or_else(bad)?;
    let prefix = host.strip_suffix(".supabase.co").ok_or_else(bad)?;
    let labels_ok = !prefix.is_empty()
        && prefix.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if !labels_ok {
        return Err(bad());
    }
    Ok(format!("https://{host}"))
}

/// Percent-encodes one topic segment per RFC 3986 (unreserved bytes kept, UTF-8 bytes as `%XX`).
pub fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn topic_segment(segment: &str, what: &str) -> CResult<String> {
    let segment = segment.trim();
    if segment.is_empty() || segment.chars().count() > 200 {
        return Err(CommentsError::Invalid(format!("{what} is missing or too long")));
    }
    if segment.chars().any(char::is_control) {
        return Err(CommentsError::Invalid(format!(
            "{what} contains control characters"
        )));
    }
    let encoded = encode_segment(segment);
    if encoded == "." || encoded == ".." {
        return Err(CommentsError::Invalid(format!(
            "{what} cannot be a dot segment"
        )));
    }
    Ok(encoded)
}

/// Topic key for an official (signed) registry mod: `v1/official/<entry-id>`.
/// `<entry-id>` is the mod id (which is also `CatalogMod.key` for official mods).
pub fn official_topic_key(entry_id: &str) -> CResult<String> {
    let id = topic_segment(entry_id, "entry id")?;
    Ok(format!("{TOPIC_VERSION}/official/{id}"))
}

/// Topic key for a third-party registry mod: `v1/registry/<source>/<entry-id>`.
/// `<source>` is the configured source id; `<entry-id>` is the mod id (`CatalogMod.key` is
/// `<source>/<entry-id>` for registry mods).
pub fn registry_topic_key(source: &str, entry_id: &str) -> CResult<String> {
    let source = topic_segment(source, "source id")?;
    let id = topic_segment(entry_id, "entry id")?;
    Ok(format!("{TOPIC_VERSION}/registry/{source}/{id}"))
}

/// Topic key for an unverified GitHub repo mod: `v1/github/<owner>/<repo>`.
pub fn github_topic_key(owner: &str, repo: &str) -> CResult<String> {
    let owner = topic_segment(owner, "GitHub owner")?;
    let repo = topic_segment(repo, "GitHub repo")?;
    Ok(format!("{TOPIC_VERSION}/github/{owner}/{repo}"))
}

fn hex_upper(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A topic segment is either unreserved ASCII or a canonical `%XX` triplet: uppercase hex digits,
/// not encoding an unreserved byte (those stay literal), decoding to valid UTF-8 without control
/// characters, and never `.` or `..`.
fn valid_topic_segment(segment: &str) -> bool {
    if segment.is_empty() || segment.len() > 200 || segment == "." || segment == ".." {
        return false;
    }
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            if i + 2 >= bytes.len() {
                return false;
            }
            let (Some(high), Some(low)) = (hex_upper(bytes[i + 1]), hex_upper(bytes[i + 2])) else {
                return false;
            };
            let value = (high << 4) | low;
            if value.is_ascii_alphanumeric() || matches!(value, b'-' | b'.' | b'_' | b'~') {
                return false;
            }
            decoded.push(value);
            i += 3;
        } else if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            decoded.push(byte);
            i += 1;
        } else {
            return false;
        }
    }
    match String::from_utf8(decoded) {
        Ok(text) => {
            !text.chars().any(char::is_control) && text != "." && text != ".."
        }
        Err(_) => false,
    }
}

/// Validates a topic key produced by the helpers above and returns it trimmed.
pub fn normalize_topic(topic: &str) -> CResult<String> {
    let topic = topic.trim();
    if topic.is_empty() || topic.len() > 512 {
        return Err(CommentsError::Invalid("invalid topic".into()));
    }
    let parts: Vec<&str> = topic.split('/').collect();
    let ok = (parts.len() == 3
        && parts[0] == TOPIC_VERSION
        && parts[1] == "official"
        && valid_topic_segment(parts[2]))
        || (parts.len() == 4
            && parts[0] == TOPIC_VERSION
            && (parts[1] == "registry" || parts[1] == "github")
            && valid_topic_segment(parts[2])
            && valid_topic_segment(parts[3]));
    if !ok {
        return Err(CommentsError::Invalid("invalid topic".into()));
    }
    Ok(topic.to_string())
}

/// Normalizes a plain-text comment body: CRLF/CR become LF, surrounding whitespace is trimmed,
/// control characters other than newline/tab are rejected, and the 2000-character cap is enforced.
pub fn normalize_body(raw: &str) -> CResult<String> {
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(CommentsError::Invalid("write something first".into()));
    }
    if trimmed.chars().count() > MAX_BODY_CHARS {
        return Err(CommentsError::Invalid(format!(
            "comments are limited to {MAX_BODY_CHARS} characters"
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CommentsError::Invalid("comments are plain text only".into()));
    }
    Ok(trimmed.to_string())
}

/// Validates an email for sign-up (the address itself is only sent to GoTrue).
pub fn validate_email(email: &str) -> CResult<String> {
    let email = email.trim();
    let ok = email.len() <= 254
        && !email.is_empty()
        && !email.chars().any(char::is_whitespace)
        && email.matches('@').count() == 1
        && !email.starts_with('@')
        && !email.ends_with('@')
        && email
            .split_once('@')
            .is_some_and(|(_, domain)| domain.contains('.') && !domain.starts_with('.'));
    if !ok {
        return Err(CommentsError::Invalid("enter a valid email address".into()));
    }
    Ok(email.to_string())
}

/// Validates a public username: 3-24 ASCII letters, digits or underscore.
pub fn validate_username(username: &str) -> CResult<String> {
    let username = username.trim();
    let ok = (3..=24).contains(&username.len())
        && username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
        return Err(CommentsError::Invalid(
            "usernames are 3-24 letters, digits or underscores".into(),
        ));
    }
    Ok(username.to_string())
}

/// Validates a password: at least 8 characters and at most bcrypt's 72-byte limit.
pub fn validate_password(password: &str) -> CResult<()> {
    if password.chars().count() < 8 {
        return Err(CommentsError::Invalid(
            "passwords need at least 8 characters".into(),
        ));
    }
    if password.len() > 72 {
        return Err(CommentsError::Invalid(
            "passwords can be at most 72 bytes".into(),
        ));
    }
    Ok(())
}

/// Validates a report reason and optional note; returns `(reason, note)`.
pub fn validate_report(reason: &str, note: Option<&str>) -> CResult<(String, String)> {
    let reason = reason.trim();
    if !matches!(reason, "spam" | "abuse" | "off_topic" | "other") {
        return Err(CommentsError::Invalid("pick a report reason".into()));
    }
    let note = note.unwrap_or("").trim().replace('\r', "");
    if note.chars().count() > MAX_REPORT_NOTE_CHARS {
        return Err(CommentsError::Invalid(format!(
            "report notes are limited to {MAX_REPORT_NOTE_CHARS} characters"
        )));
    }
    if note.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(CommentsError::Invalid("report notes are plain text".into()));
    }
    Ok((reason.to_string(), note))
}

/// Keyset cursor for comment lists: the last comment's `(created_at, id)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommentCursor {
    pub created_at: String,
    pub id: String,
}

/// One comment as the UI sees it. Never contains an email address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub topic: String,
    pub author_id: String,
    pub author_username: String,
    pub body: String,
    pub created_at: String,
    pub edited_at: Option<String>,
}

/// One page of comments plus the cursor for the next (older) page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommentPage {
    pub comments: Vec<Comment>,
    pub next_cursor: Option<CommentCursor>,
}

/// Public profile of a commenter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub user_id: String,
    pub username: String,
    #[serde(default)]
    pub created_at: Option<String>,
}

/// Current session snapshot for the UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInfo {
    pub configured: bool,
    pub signed_in: bool,
    pub profile: Option<Profile>,
    /// Whether the account has a verified TOTP factor. Posting works with or without it.
    pub totp_enabled: bool,
}

/// Result of a sign-up: a session when email confirmation is off, otherwise pending confirmation.
/// This is what the UI receives; tokens are never serialized to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignUpResult {
    pub needs_email_confirmation: bool,
    pub session: SessionInfo,
}

/// Internal sign-up outcome: the UI result plus tokens for the shell's credential vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignUpOutcome {
    pub result: SignUpResult,
    pub tokens: Option<Tokens>,
}

/// GoTrue token pair plus its expiry. Stored in the OS credential vault by the shell.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds after which the access token should be refreshed.
    pub expires_at: i64,
}

/// A started TOTP enrollment: the authenticator secret and QR data exactly as GoTrue returns it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TotpEnroll {
    pub factor_id: String,
    pub secret: String,
    pub uri: String,
    pub qr_code: String,
}

#[derive(Debug, Deserialize)]
struct RawComment {
    id: String,
    topic: String,
    author_id: String,
    body: String,
    created_at: String,
    #[serde(default)]
    edited_at: Option<String>,
    author: Option<RawAuthor>,
}

#[derive(Debug, Deserialize)]
struct RawAuthor {
    username: String,
}

impl From<RawComment> for Comment {
    fn from(raw: RawComment) -> Self {
        Comment {
            id: raw.id,
            topic: raw.topic,
            author_id: raw.author_id,
            author_username: raw
                .author
                .map(|a| a.username)
                .unwrap_or_else(|| "unknown".into()),
            body: raw.body,
            created_at: raw.created_at,
            edited_at: raw.edited_at,
        }
    }
}

/// Builds the PostgREST query string for one keyset page of a topic. Asks for one extra row so the
/// caller knows whether an older page exists. `before` selects comments older than that cursor.
pub fn list_query(topic: &str, before: Option<&CommentCursor>, limit: usize) -> String {
    let limit = limit.clamp(1, PAGE_MAX);
    let topic = encode_segment(topic);
    let mut q = format!(
        "select={COMMENT_SELECT}&topic=eq.{topic}&deleted_at=is.null&order=created_at.desc,id.desc&limit={}",
        limit + 1
    );
    if let Some(cursor) = before {
        let created = encode_segment(&cursor.created_at);
        let id = encode_segment(&cursor.id);
        q.push_str(&format!(
            "&or=(created_at.lt.{created},and(created_at.eq.{created},id.lt.{id}))"
        ));
    }
    q
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Blocking HTTPS client for one Supabase project. The helpers above are pure and unit-tested;
/// no test touches the network.
pub struct CommentsClient {
    cfg: CommentsConfig,
    http: reqwest::blocking::Client,
}

impl CommentsClient {
    pub fn new(cfg: CommentsConfig) -> CResult<Self> {
        let http = reqwest::blocking::Client::builder()
            .user_agent(concat!(
                "aVIary/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/CrumbleCode/aVIary)"
            ))
            .https_only(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|e| CommentsError::Network(e.to_string()))?;
        Ok(CommentsClient { cfg, http })
    }

    pub fn config(&self) -> &CommentsConfig {
        &self.cfg
    }

    fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> CResult<(u16, Value)> {
        let mut req = self.http.request(method, url);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req
            .send()
            .map_err(|e| CommentsError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .map_err(|e| CommentsError::Network(e.to_string()))?;
        let value = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        if (200..300).contains(&status) {
            Ok((status, value))
        } else {
            Err(map_error(status, &value))
        }
    }

    fn headers_for(&self, token: &str, json_body: bool) -> Vec<(&'static str, String)> {
        let mut headers = vec![
            ("apikey", self.cfg.anon_key.clone()),
            ("Authorization", bearer(token)),
        ];
        if json_body {
            headers.push(("Content-Type", "application/json".into()));
        }
        headers
    }

    fn send_vec(
        &self,
        method: reqwest::Method,
        url: &str,
        headers: &[(&'static str, String)],
        body: Option<&Value>,
    ) -> CResult<(u16, Value)> {
        let pairs: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect();
        self.send(method, url, &pairs, body)
    }

    fn auth_post_json(
        &self,
        path: &str,
        headers: &[(&'static str, String)],
        body: &Value,
    ) -> CResult<Value> {
        let url = self.cfg.auth_url(path);
        let (_, value) = self.send_vec(reqwest::Method::POST, &url, headers, Some(body))?;
        Ok(value)
    }

    /// `POST /auth/v1/signup` with the username in user metadata (the SQL trigger builds the
    /// public profile). Checks username availability first for a clear message.
    pub fn sign_up(&self, email: &str, username: &str, password: &str) -> CResult<SignUpOutcome> {
        let email = validate_email(email)?;
        let username = validate_username(username)?;
        validate_password(password)?;

        let anon = self.headers_for(&self.cfg.anon_key, true);
        let url = self.cfg.rest_url("/rpc/username_available");
        let (_, available) = self.send_vec(
            reqwest::Method::POST,
            &url,
            &anon,
            Some(&json!({ "p_username": username })),
        )?;
        if available.as_bool() == Some(false) {
            return Err(CommentsError::Conflict("that username is taken".into()));
        }

        let body = json!({
            "email": email,
            "password": password,
            "data": { "username": username },
        });
        let value = self.auth_post_json("/signup", &anon, &body)?;
        if value.get("access_token").and_then(Value::as_str).is_some() {
            let tokens = parse_tokens(&value)?;
            let session = self.session_info(&tokens)?;
            Ok(SignUpOutcome {
                result: SignUpResult {
                    needs_email_confirmation: false,
                    session,
                },
                tokens: Some(tokens),
            })
        } else {
            Ok(SignUpOutcome {
                result: SignUpResult {
                    needs_email_confirmation: true,
                    session: SessionInfo {
                        configured: true,
                        signed_in: false,
                        profile: None,
                        totp_enabled: false,
                    },
                },
                tokens: None,
            })
        }
    }

    /// Signs in with an email (GoTrue password grant) or a username (through the `comments-signin`
    /// Edge Function, which resolves the username server-side without exposing the email).
    pub fn sign_in(&self, identifier: &str, password: &str) -> CResult<Tokens> {
        let identifier = identifier.trim();
        if identifier.is_empty() || password.is_empty() {
            return Err(CommentsError::Invalid(
                "enter your username or email and your password".into(),
            ));
        }
        let value = if identifier.contains('@') {
            let email = validate_email(identifier)?;
            let anon = self.headers_for(&self.cfg.anon_key, true);
            let body = json!({ "email": email, "password": password });
            self.auth_post_json("/token?grant_type=password", &anon, &body)?
        } else {
            let username = validate_username(identifier)?;
            let anon = self.headers_for(&self.cfg.anon_key, true);
            let url = self.cfg.functions_url("comments-signin");
            let body = json!({ "username": username, "password": password });
            let (_, value) = self.send_vec(reqwest::Method::POST, &url, &anon, Some(&body))?;
            if value.get("access_token").and_then(Value::as_str).is_none() {
                return Err(CommentsError::Auth("invalid username or password".into()));
            }
            value
        };
        parse_tokens(&value)
    }

    /// Exchanges a refresh token for a new token pair (rotation: save the returned pair).
    pub fn refresh(&self, refresh_token: &str) -> CResult<Tokens> {
        if refresh_token.is_empty() {
            return Err(CommentsError::Auth("session expired; sign in again".into()));
        }
        let anon = self.headers_for(&self.cfg.anon_key, true);
        let body = json!({ "refresh_token": refresh_token });
        let value = self.auth_post_json("/token?grant_type=refresh_token", &anon, &body)?;
        parse_tokens(&value)
    }

    /// Revokes the session server-side (best effort; the shell clears the vault either way).
    pub fn sign_out(&self, access_token: &str) -> CResult<()> {
        let headers = self.headers_for(access_token, true);
        let url = self.cfg.auth_url("/logout");
        self.send_vec(reqwest::Method::POST, &url, &headers, Some(&json!({})))?;
        Ok(())
    }

    /// Fetches the user (`id` and whether a verified TOTP factor exists) plus the public profile.
    pub fn session_info(&self, tokens: &Tokens) -> CResult<SessionInfo> {
        let headers = self.headers_for(&tokens.access_token, false);
        let url = self.cfg.auth_url("/user");
        let (_, user) = self.send_vec(reqwest::Method::GET, &url, &headers, None)?;
        let user_id = user
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| CommentsError::Auth("session expired; sign in again".into()))?
            .to_string();
        let totp_enabled = user
            .get("factors")
            .and_then(Value::as_array)
            .is_some_and(|factors| {
                factors.iter().any(|f| {
                    f.get("factor_type").and_then(Value::as_str) == Some("totp")
                        && f.get("status").and_then(Value::as_str) == Some("verified")
                })
            });
        let profile = self.fetch_profile(&tokens.access_token, &user_id)?;
        Ok(SessionInfo {
            configured: true,
            signed_in: true,
            profile: Some(profile),
            totp_enabled,
        })
    }

    fn fetch_profile(&self, access_token: &str, user_id: &str) -> CResult<Profile> {
        let headers = self.headers_for(access_token, false);
        let url = self.cfg.rest_url(&format!(
            "/profiles?user_id=eq.{}&select=user_id,username,created_at",
            encode_segment(user_id)
        ));
        let (_, value) = self.send_vec(reqwest::Method::GET, &url, &headers, None)?;
        let first = value
            .as_array()
            .and_then(|rows| rows.first())
            .ok_or_else(|| CommentsError::NotFound("profile not found".into()))?;
        serde_json::from_value::<Profile>(first.clone())
            .map_err(|e| CommentsError::Other(format!("profile: {e}")))
    }

    /// Starts TOTP enrollment for the signed-in user. Enrollment is optional; posting works without
    /// it and unverified factors do not count as enabled.
    pub fn totp_enroll_start(
        &self,
        access_token: &str,
        friendly_name: &str,
    ) -> CResult<TotpEnroll> {
        let headers = self.headers_for(access_token, true);
        let body = json!({
            "factor_type": "totp",
            "friendly_name": friendly_name,
            "issuer": "aVIary",
        });
        let value = self.auth_post_json("/factors", &headers, &body)?;
        let factor_id = value
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| CommentsError::Other("TOTP enrollment returned no factor".into()))?
            .to_string();
        let totp = value
            .get("totp")
            .ok_or_else(|| CommentsError::Other("TOTP enrollment returned no secret".into()))?;
        let field = |name: &str| -> CResult<String> {
            totp.get(name)
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| CommentsError::Other(format!("TOTP enrollment missing {name}")))
        };
        Ok(TotpEnroll {
            factor_id,
            secret: field("secret")?,
            uri: field("uri")?,
            qr_code: field("qr_code")?,
        })
    }

    /// Verifies a fresh TOTP code for a factor: creates a challenge, then verifies it. Works both
    /// for finishing enrollment (unverified factor) and for a sign-in challenge (verified factor).
    pub fn totp_verify(&self, access_token: &str, factor_id: &str, code: &str) -> CResult<Tokens> {
        let code = code.trim();
        if code.is_empty() || !code.bytes().all(|b| b.is_ascii_digit()) || code.len() > 10 {
            return Err(CommentsError::Invalid("enter the 6-digit code".into()));
        }
        let factor_id = encode_segment(factor_id.trim());
        if factor_id.is_empty() {
            return Err(CommentsError::Invalid("missing TOTP factor".into()));
        }
        let headers = self.headers_for(access_token, true);
        let challenge_path = format!("/factors/{factor_id}/challenge");
        let challenge = self.auth_post_json(&challenge_path, &headers, &json!({}))?;
        let challenge_id = challenge
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| CommentsError::Other("TOTP challenge returned no id".into()))?
            .to_string();
        let verify_path = format!("/factors/{factor_id}/verify");
        let body = json!({ "challenge_id": challenge_id, "code": code });
        let value = self.auth_post_json(&verify_path, &headers, &body)?;
        parse_tokens(&value)
    }

    /// Lists one page of comments for `topic` (public read; newest first, keyset pagination).
    pub fn list(
        &self,
        topic: &str,
        before: Option<&CommentCursor>,
        limit: Option<usize>,
    ) -> CResult<CommentPage> {
        let topic = normalize_topic(topic)?;
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let url = self
            .cfg
            .rest_url(&format!("/comments?{}", list_query(&topic, before, limit)));
        let headers = self.headers_for(&self.cfg.anon_key, false);
        let (_, value) = self.send_vec(reqwest::Method::GET, &url, &headers, None)?;
        let mut rows = parse_comments(&value)?;
        let next_cursor = if rows.len() > limit {
            rows.truncate(limit);
            rows.last().map(|c| CommentCursor {
                created_at: c.created_at.clone(),
                id: c.id.clone(),
            })
        } else {
            None
        };
        Ok(CommentPage {
            comments: rows,
            next_cursor,
        })
    }

    /// Adds a comment. `author_id` is forced to `auth.uid()` by the database trigger.
    pub fn add(&self, access_token: &str, topic: &str, body: &str) -> CResult<Comment> {
        let topic = normalize_topic(topic)?;
        let body = normalize_body(body)?;
        let headers = self.headers_for(access_token, true);
        let url = self.cfg.rest_url(&format!("/comments?select={COMMENT_SELECT}"));
        let req_headers = with_prefer(headers, "return=representation");
        let (_, value) = self.send_vec(
            reqwest::Method::POST,
            &url,
            &req_headers,
            Some(&json!({ "topic": topic, "body": body })),
        )?;
        first_comment(&value)
    }

    /// Edits the body of the caller's own comment (moderators may edit any). The database stamps
    /// `edited_at`.
    pub fn edit(&self, access_token: &str, id: &str, body: &str) -> CResult<Comment> {
        let id = encode_segment(id.trim());
        if id.is_empty() {
            return Err(CommentsError::Invalid("missing comment id".into()));
        }
        let body = normalize_body(body)?;
        let headers = self.headers_for(access_token, true);
        let url = self
            .cfg
            .rest_url(&format!("/comments?id=eq.{id}&select={COMMENT_SELECT}"));
        let req_headers = with_prefer(headers, "return=representation");
        let (_, value) = self.send_vec(
            reqwest::Method::PATCH,
            &url,
            &req_headers,
            Some(&json!({ "body": body })),
        )?;
        first_comment(&value)
    }

    /// Soft-deletes the caller's own comment (moderators may delete any). The trigger stamps
    /// `deleted_at` server-side and refuses to restore it later.
    pub fn delete(&self, access_token: &str, id: &str) -> CResult<()> {
        let id = encode_segment(id.trim());
        if id.is_empty() {
            return Err(CommentsError::Invalid("missing comment id".into()));
        }
        let headers = self.headers_for(access_token, true);
        let url = self
            .cfg
            .rest_url(&format!("/comments?id=eq.{id}&select={COMMENT_SELECT}"));
        let req_headers = with_prefer(headers, "return=representation");
        // Any non-null timestamp marks the row for deletion; the SQL trigger replaces it with now()
        // and rejects the change if the body moved in the same request.
        let (_, value) = self.send_vec(
            reqwest::Method::PATCH,
            &url,
            &req_headers,
            Some(&json!({ "deleted_at": "1970-01-01T00:00:00+00:00" })),
        )?;
        first_comment(&value).map(|_| ())
    }

    /// Reports a comment for moderator review. The database stamps the reporter and requires a
    /// live comment; duplicate reports from one user conflict.
    pub fn report(
        &self,
        access_token: &str,
        id: &str,
        reason: &str,
        note: Option<&str>,
    ) -> CResult<()> {
        let id = encode_segment(id.trim());
        if id.is_empty() {
            return Err(CommentsError::Invalid("missing comment id".into()));
        }
        let (reason, note) = validate_report(reason, note)?;
        let headers = self.headers_for(access_token, true);
        let url = self.cfg.rest_url("/reports");
        let body = json!({ "comment_id": id, "reason": reason, "note": note });
        self.send_vec(reqwest::Method::POST, &url, &headers, Some(&body))?;
        Ok(())
    }
}

fn with_prefer(
    mut headers: Vec<(&'static str, String)>,
    prefer: &str,
) -> Vec<(&'static str, String)> {
    headers.push(("Prefer", prefer.to_string()));
    headers
}

fn parse_comments(value: &Value) -> CResult<Vec<Comment>> {
    let rows = value
        .as_array()
        .ok_or_else(|| CommentsError::Other("unexpected comments response".into()))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let raw: RawComment = serde_json::from_value(row.clone())
            .map_err(|e| CommentsError::Other(format!("comment: {e}")))?;
        out.push(Comment::from(raw));
    }
    Ok(out)
}

fn first_comment(value: &Value) -> CResult<Comment> {
    let comments = parse_comments(value)?;
    let first = comments
        .into_iter()
        .next()
        .ok_or_else(|| CommentsError::NotFound("comment not found".into()))?;
    Ok(first)
}

fn parse_tokens(value: &Value) -> CResult<Tokens> {
    let field = |name: &str| -> CResult<String> {
        value
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .ok_or_else(|| CommentsError::Auth("the server did not return a session".into()))
    };
    let access_token = field("access_token")?;
    let refresh_token = field("refresh_token")?;
    let expires_at = value
        .get("expires_at")
        .and_then(Value::as_i64)
        .or_else(|| {
            value
                .get("expires_in")
                .and_then(Value::as_i64)
                .map(|secs| unix_now() + secs)
        })
        .unwrap_or_else(|| unix_now() + 3600);
    Ok(Tokens {
        access_token,
        refresh_token,
        expires_at,
    })
}

/// Maps a GoTrue/PostgREST error payload to a [`CommentsError`]. Raw server text is never passed
/// on: only an allowlist of our own trigger messages selects a kind, and every message is fixed.
fn map_error(status: u16, value: &Value) -> CommentsError {
    let code = value
        .get("error_code")
        .and_then(Value::as_str)
        .or_else(|| value.get("code").and_then(Value::as_str))
        .unwrap_or("");
    let raw = value
        .get("error_description")
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| value.get("msg").and_then(Value::as_str))
        .or_else(|| value.get("error").and_then(Value::as_str))
        .unwrap_or("");
    let error = value.get("error").and_then(Value::as_str).unwrap_or("");
    let lower = raw.to_ascii_lowercase();
    let error_lower = error.to_ascii_lowercase();

    // Known database trigger messages (allowlist): each maps to one fixed error.
    if raw.contains("rate_limited") {
        return CommentsError::RateLimited(
            "you are commenting too fast; wait a few minutes".into(),
        );
    }
    if raw.contains("empty_body") || raw.contains("body_too_long") {
        return CommentsError::Invalid("comments are 1-2000 characters of plain text".into());
    }
    if raw.contains("comment_not_found") {
        return CommentsError::NotFound("comment not found".into());
    }
    if raw.contains("not_a_moderator") {
        return CommentsError::Forbidden("only moderators can do that".into());
    }
    if raw.contains("not_authenticated") {
        return CommentsError::Auth("sign in first".into());
    }
    if raw.contains("username_taken")
        || raw.contains("duplicate key")
        || raw.contains("profiles_username")
        || raw.contains("reports_one_per_user")
        || code == "23505"
    {
        return CommentsError::Conflict("that username or report already exists".into());
    }
    if raw.contains("validation_failed") {
        return CommentsError::Invalid("invalid username or password".into());
    }

    // GoTrue authentication outcomes.
    if lower.contains("mfa") || error_lower.contains("mfa") || code.contains("mfa") {
        return CommentsError::MfaRequired("verify your authenticator code".into());
    }
    if error_lower == "invalid_grant"
        || error_lower == "invalid_credentials"
        || lower.contains("invalid_grant")
        || lower.contains("invalid refresh token")
        || lower.contains("invalid login credentials")
        || lower.contains("refresh token not found")
    {
        return CommentsError::Auth("invalid username, password or session".into());
    }

    match status {
        400 | 422 => CommentsError::Invalid("the comments request was rejected".into()),
        401 => CommentsError::Auth("sign in first".into()),
        403 => CommentsError::Forbidden("you cannot do that".into()),
        404 => CommentsError::NotFound("not found".into()),
        409 => CommentsError::Conflict("that username or report already exists".into()),
        429 => CommentsError::RateLimited("too many requests; try again later".into()),
        500..=599 => {
            CommentsError::Other("the comments server had a problem; try again".into())
        }
        _ => CommentsError::Other(format!("comments request failed ({status})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_segment_unreserved_and_utf8() {
        assert_eq!(encode_segment("Kerosenes_Mod-1.2~"), "Kerosenes_Mod-1.2~");
        assert_eq!(encode_segment("a/b c"), "a%2Fb%20c");
        assert_eq!(encode_segment("café"), "caf%C3%A9");
        assert_eq!(encode_segment("100%"), "100%25");
    }

    #[test]
    fn builds_versioned_topic_keys() {
        assert_eq!(official_topic_key("larpcity-night").unwrap(), "v1/official/larpcity-night");
        assert_eq!(
            registry_topic_key("list-1234abcd", "my mod/v2").unwrap(),
            "v1/registry/list-1234abcd/my%20mod%2Fv2"
        );
        assert_eq!(
            github_topic_key("CrumbleCode", "aVIary").unwrap(),
            "v1/github/CrumbleCode/aVIary"
        );
    }

    #[test]
    fn topic_helpers_reject_empty_or_control_segments() {
        assert!(official_topic_key("").is_err());
        assert!(official_topic_key(".").is_err());
        assert!(official_topic_key("..").is_err());
        assert!(official_topic_key("a\nb").is_err());
        assert!(registry_topic_key("", "m").is_err());
        assert!(registry_topic_key("..", "m").is_err());
        assert!(github_topic_key("owner", "re\npo").is_err());
        assert!(github_topic_key("..", "repo").is_err());
        assert!(github_topic_key(&"x".repeat(201), "repo").is_err());
    }

    #[test]
    fn normalizes_topics_and_rejects_bad_shapes() {
        assert_eq!(normalize_topic(" v1/official/a ").unwrap(), "v1/official/a");
        assert!(normalize_topic("v1/official/").is_err());
        assert!(normalize_topic("v1/official/a/b").is_err());
        assert!(normalize_topic("v2/official/a").is_err());
        assert!(normalize_topic("v1/registry/source/mod").is_ok());
        assert!(normalize_topic("v1/github/owner/repo").is_ok());
        assert!(normalize_topic("v1/github/owner").is_err());
        assert!(normalize_topic("v1/registry/source/mod/extra").is_err());
        assert!(normalize_topic("v1/official/a b").is_err());
        assert!(normalize_topic("").is_err());
        // Canonical percent-encoding only: uppercase hex, no unreserved bytes encoded, no dot
        // segments, decodes to UTF-8 without control characters.
        assert!(normalize_topic("v1/official/a%20b").is_ok());
        assert!(normalize_topic("v1/registry/list-1/my%20mod%2Fv2").is_ok());
        assert!(normalize_topic("v1/official/caf%C3%A9").is_ok());
        assert!(normalize_topic("v1/official/100%25").is_ok());
        assert!(normalize_topic("v1/official/a%2fb").is_err());
        assert!(normalize_topic("v1/official/a%2").is_err());
        assert!(normalize_topic("v1/official/a%").is_err());
        assert!(normalize_topic("v1/official/%41bc").is_err());
        assert!(normalize_topic("v1/official/%2E").is_err());
        assert!(normalize_topic("v1/official/%2e%2e").is_err());
        assert!(normalize_topic("v1/official/.").is_err());
        assert!(normalize_topic("v1/official/..").is_err());
        assert!(normalize_topic("v1/registry/../mod").is_err());
        assert!(normalize_topic("v1/registry/%2E%2E/mod").is_err());
        assert!(normalize_topic("v1/official/a%0Ab").is_err());
        assert!(normalize_topic("v1/official/a%00b").is_err());
        assert!(normalize_topic("v1/official/a%FF").is_err());
    }

    #[test]
    fn normalizes_comment_bodies() {
        assert_eq!(normalize_body("  hi\r\nthere  ").unwrap(), "hi\nthere");
        assert_eq!(normalize_body("a\tb").unwrap(), "a\tb");
        assert!(normalize_body("   ").is_err());
        assert!(normalize_body("bad\u{0007}bell").is_err());
        assert!(normalize_body(&"x".repeat(MAX_BODY_CHARS)).is_ok());
        assert!(normalize_body(&"x".repeat(MAX_BODY_CHARS + 1)).is_err());
    }

    #[test]
    fn validates_account_fields() {
        assert_eq!(validate_email(" a@b.co ").unwrap(), "a@b.co");
        assert!(validate_email("nope").is_err());
        assert!(validate_email("@b.co").is_err());
        assert!(validate_email("a@b").is_err());
        assert_eq!(validate_username(" a_b1 ").unwrap(), "a_b1");
        assert!(validate_username("ab").is_err());
        assert!(validate_username("has space").is_err());
        assert!(validate_username("café").is_err());
        assert!(validate_password("short").is_err());
        assert!(validate_password("longenough").is_ok());
        assert!(validate_password(&"x".repeat(73)).is_err());
    }

    #[test]
    fn validates_reports() {
        let (reason, note) = validate_report("spam", Some("  hi \r\n")).unwrap();
        assert_eq!(reason, "spam");
        assert_eq!(note, "hi");
        assert!(validate_report("other", None).is_ok());
        assert!(validate_report("rude", None).is_err());
        assert!(validate_report("spam", Some(&"x".repeat(MAX_REPORT_NOTE_CHARS + 1))).is_err());
    }

    #[test]
    fn list_query_uses_keyset_pagination() {
        let expected_start = concat!(
            "select=id,topic,author_id,body,created_at,edited_at,",
            "author:profiles!comments_author_id_fkey(username)",
            "&topic=eq.v1%2Fofficial%2Fa%2520b",
            "&deleted_at=is.null",
            "&order=created_at.desc,id.desc&limit=31"
        );
        let first = list_query("v1/official/a%20b", None, 30);
        assert!(first.starts_with(expected_start));
        assert!(!first.contains("&or="));

        let cursor = CommentCursor {
            created_at: "2026-01-02T03:04:05+00:00".into(),
            id: "00000000-0000-0000-0000-000000000001".into(),
        };
        let second = list_query("v1/github/a/b", Some(&cursor), 999);
        assert!(second.contains("&limit=101"));
        let expected_or = concat!(
            "&or=(created_at.lt.2026-01-02T03%3A04%3A05%2B00%3A00,",
            "and(created_at.eq.2026-01-02T03%3A04%3A05%2B00%3A00,",
            "id.lt.00000000-0000-0000-0000-000000000001))"
        );
        assert!(second.contains(expected_or));
    }

    #[test]
    fn parses_auth_and_rest_error_shapes() {
        let rate = json!({ "code": "P0001", "message": "rate_limited: at most 5 comments" });
        assert_eq!(map_error(400, &rate).kind(), "rate_limited");

        let dup = json!({ "code": "23505", "message": "duplicate key value" });
        assert_eq!(map_error(409, &dup).kind(), "conflict");

        let creds = json!({
            "error": "invalid_grant",
            "error_description": "Invalid login credentials"
        });
        assert_eq!(map_error(400, &creds).kind(), "auth");

        let forbidden = json!({ "message": "not_a_moderator" });
        assert_eq!(map_error(403, &forbidden).kind(), "forbidden");

        let unauth = json!({ "message": "not_authenticated" });
        assert_eq!(map_error(400, &unauth).kind(), "auth");

        let missing = json!({ "message": "comment_not_found" });
        assert_eq!(map_error(400, &missing).kind(), "not_found");

        let too_many = json!({ "error": "over_request_rate_limit" });
        assert_eq!(map_error(429, &too_many).kind(), "rate_limited");

        let body = json!({ "message": "body_too_long" });
        assert_eq!(map_error(400, &body).kind(), "invalid");

        // Raw server text (including a would-be HTML payload or email) never reaches the detail.
        let raw = json!({
            "message": "<script>alert('x')</script> secret@example.test",
            "error_description": "<b>boom</b>"
        });
        let mapped = map_error(400, &raw);
        assert_eq!(mapped.kind(), "invalid");
        assert!(!mapped.to_string().contains("script"));
        assert!(!mapped.to_string().contains("boom"));
        assert!(!mapped.to_string().contains("secret@example.test"));

        let server = json!({ "message": "Database error: relation \"users\" leak@example.test" });
        let mapped = map_error(500, &server);
        assert_eq!(mapped.kind(), "other");
        assert!(!mapped.to_string().contains("Database error"));
        assert!(!mapped.to_string().contains("leak@example.test"));
    }

    #[test]
    fn token_response_handles_expires_in() {
        let v = json!({ "access_token": "a", "refresh_token": "r", "expires_in": 600 });
        let t = parse_tokens(&v).unwrap();
        assert_eq!(t.access_token, "a");
        assert_eq!(t.refresh_token, "r");
        assert!(t.expires_at > unix_now());
        assert!(parse_tokens(&json!({ "access_token": "a" })).is_err());
    }

    #[test]
    fn config_validation_requires_https_origin_and_key() {
        let ok = CommentsConfig {
            url: "https://abc.supabase.co/".into(),
            anon_key: " sb_publishable_x ".into(),
        }
        .validate()
        .unwrap();
        assert_eq!(ok.url, "https://abc.supabase.co");
        assert_eq!(ok.anon_key, "sb_publishable_x");

        let allowed = [
            "https://abc.supabase.co",
            "https://abc.supabase.co/",
            "https://project-ref-123.supabase.co",
        ];
        for url in allowed {
            let cfg = CommentsConfig { url: url.into(), anon_key: "k".into() };
            let canonical = url.trim_start_matches("https://").trim_end_matches('/');
            assert_eq!(cfg.validate().unwrap().url, format!("https://{canonical}"));
        }

        for bad in [
            "http://abc.supabase.co",
            "https://abc.supabase.co/rest/v1",
            "https://abc.supabase.co//",
            "https://user:pass@abc.supabase.co",
            "https://user@abc.supabase.co",
            "https://abc.supabase.co:8443",
            "https://abc.supabase.co:443",
            "https://abc.supabase.co?x=1",
            "https://abc.supabase.co/?x=1",
            "https://abc.supabase.co#frag",
            "https://abc.supabase.co.evil.test",
            "https://evil-supabase.co",
            "https://.supabase.co",
            "https://a..supabase.co",
            "https://-bad.supabase.co",
            "https://abc.supabase.co ",
            " https://abc.supabase.co",
            "https://abc.supabase.co/\n",
            "https://abc.supabase.co\t",
            "",
        ] {
            let cfg = CommentsConfig { url: bad.into(), anon_key: "k".into() };
            assert_eq!(
                cfg.validate().unwrap_err().kind(),
                "comments_not_configured",
                "URL should be rejected: {bad:?}"
            );
        }
        for bad_key in ["", " ", "a b"] {
            let cfg = CommentsConfig {
                url: "https://abc.supabase.co".into(),
                anon_key: bad_key.into(),
            };
            assert_eq!(cfg.validate().unwrap_err().kind(), "comments_not_configured");
        }
        let long_key = "x".repeat(1001);
        let cfg = CommentsConfig { url: "https://abc.supabase.co".into(), anon_key: long_key };
        assert_eq!(cfg.validate().unwrap_err().kind(), "comments_not_configured");
    }

    #[test]
    fn comments_response_maps_author_username() {
        let value = json!([{
            "id": "c1",
            "topic": "v1/official/demo",
            "author_id": "u1",
            "body": "hello",
            "created_at": "2026-01-01T00:00:00+00:00",
            "edited_at": null,
            "author": { "username": "alex" }
        }]);
        let list = parse_comments(&value).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].author_username, "alex");
        assert_eq!(list[0].edited_at, None);
    }
}
