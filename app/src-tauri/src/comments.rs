//! Tauri commands for the comments system: Supabase Auth (GoTrue), PostgREST and TOTP, with the
//! session tokens kept in the OS credential vault (Windows Credential Manager via `keyring`).
//!
//! All network and vault work runs on a blocking thread through [`super::blocking`]. Errors come
//! back as `{ kind, detail }`, with the kinds produced by `CommentsError::kind()`.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use aviary_core::comments::{
    Comment, CommentCursor, CommentPage, CommentsClient, CommentsConfig, CommentsError,
    SessionInfo, SignUpResult, Tokens, TotpEnroll,
};
use aviary_core::paths;

use super::{Res, UiError, blocking, lock};

const VAULT_SERVICE: &str = "aviary-comments";
const VAULT_ACCOUNT: &str = "session";

/// Serializes token refresh and vault writes so two commands never rotate the same refresh token.
static AUTH_LOCK: Mutex<()> = Mutex::new(());

/// What the OS credential vault stores: the token pair plus the project URL it belongs to, so a
/// changed configuration never reuses an old project's session.
#[derive(Debug, Serialize, Deserialize)]
struct StoredSession {
    #[serde(default)]
    project_url: String,
    tokens: Tokens,
}

impl From<CommentsError> for UiError {
    fn from(e: CommentsError) -> Self {
        let detail = paths::redact(&e.to_string());
        UiError {
            kind: e.kind().into(),
            detail,
        }
    }
}

/// OS credential vault for the session tokens. Windows uses Credential Manager through `keyring`;
/// other platforms are not shipped and report a clear error.
#[cfg(target_os = "windows")]
mod vault {
    use super::{CommentsError, StoredSession, VAULT_ACCOUNT, VAULT_SERVICE};

    fn entry() -> Result<keyring::Entry, CommentsError> {
        keyring::Entry::new(VAULT_SERVICE, VAULT_ACCOUNT)
            .map_err(|e| CommentsError::Other(format!("credential vault: {e}")))
    }

    pub fn load() -> Result<Option<StoredSession>, CommentsError> {
        let entry = entry()?;
        match entry.get_password() {
            Ok(text) => serde_json::from_str::<StoredSession>(&text).map(Some).map_err(|_| {
                CommentsError::Auth("stored session is unreadable; sign in again".into())
            }),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CommentsError::Other(format!("credential vault: {e}"))),
        }
    }

    pub fn save(session: &StoredSession) -> Result<(), CommentsError> {
        let text = serde_json::to_string(session)
            .map_err(|e| CommentsError::Other(format!("session: {e}")))?;
        entry()?
            .set_password(&text)
            .map_err(|e| CommentsError::Other(format!("credential vault: {e}")))
    }

    pub fn clear() -> Result<(), CommentsError> {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CommentsError::Other(format!("credential vault: {e}"))),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod vault {
    use super::{CommentsError, StoredSession};

    fn unavailable<T>() -> Result<T, CommentsError> {
        Err(CommentsError::Other(
            "the OS credential vault is only wired up on Windows".into(),
        ))
    }

    pub fn load() -> Result<Option<StoredSession>, CommentsError> {
        unavailable()
    }

    pub fn save(_session: &StoredSession) -> Result<(), CommentsError> {
        unavailable()
    }

    pub fn clear() -> Result<(), CommentsError> {
        unavailable()
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn signed_out(configured: bool) -> SessionInfo {
    SessionInfo {
        configured,
        signed_in: false,
        profile: None,
        totp_enabled: false,
    }
}

fn client() -> Res<CommentsClient> {
    let cfg = CommentsConfig::load(&paths::data_home())?;
    CommentsClient::new(cfg).map_err(Into::into)
}

/// Loads the vault session only when it belongs to the currently configured project; a session from
/// another project URL is cleared so it can never be sent to the new project.
fn load_tokens(client: &CommentsClient) -> Result<Option<Tokens>, CommentsError> {
    let Some(stored) = vault::load()? else {
        return Ok(None);
    };
    if stored.project_url != client.config().url {
        let _ = vault::clear();
        return Ok(None);
    }
    Ok(Some(stored.tokens))
}

fn save_tokens(client: &CommentsClient, tokens: &Tokens) -> Result<(), CommentsError> {
    vault::save(&StoredSession {
        project_url: client.config().url.clone(),
        tokens: tokens.clone(),
    })
}

/// Exchanges the refresh token and persists the rotated pair. Only a definitive auth rejection
/// clears the vault; network, rate-limit and server errors keep the stored session for a retry.
fn refresh(client: &CommentsClient, tokens: Tokens) -> Res<Tokens> {
    match client.refresh(&tokens.refresh_token) {
        Ok(fresh) => {
            save_tokens(client, &fresh)?;
            Ok(fresh)
        }
        Err(CommentsError::Auth(_)) => {
            let _ = vault::clear();
            Err(CommentsError::Auth("your session expired; sign in again".into()).into())
        }
        Err(e) => Err(e.into()),
    }
}

/// Runs an authenticated call: refreshes a near-expired token up front, and retries once after a
/// refresh when the server rejects the access token.
fn with_auth<T>(f: impl Fn(&CommentsClient, &Tokens) -> Result<T, CommentsError>) -> Res<T> {
    let _guard = lock(&AUTH_LOCK);
    let client = client()?;
    let mut tokens =
        load_tokens(&client)?.ok_or_else(|| CommentsError::Auth("sign in to comment".into()))?;
    if tokens.expires_at <= now_unix() + 60 {
        tokens = refresh(&client, tokens)?;
    }
    match f(&client, &tokens) {
        Ok(value) => Ok(value),
        Err(CommentsError::Auth(_)) => {
            let tokens = refresh(&client, tokens)?;
            f(&client, &tokens).map_err(Into::into)
        }
        Err(e) => Err(e.into()),
    }
}

fn totp_finish(factor_id: String, code: String) -> Res<SessionInfo> {
    with_auth(|client, tokens| {
        let fresh = client.totp_verify(&tokens.access_token, &factor_id, &code)?;
        save_tokens(client, &fresh)?;
        client.session_info(&fresh)
    })
}

#[tauri::command]
pub(crate) async fn comments_session() -> Res<SessionInfo> {
    blocking(|| {
        let home = paths::data_home();
        let cfg = match CommentsConfig::load(&home) {
            Ok(cfg) => cfg,
            Err(CommentsError::NotConfigured(_)) => return Ok(signed_out(false)),
            Err(e) => return Err(e.into()),
        };
        let client = CommentsClient::new(cfg)?;
        let _guard = lock(&AUTH_LOCK);
        let Some(tokens) = load_tokens(&client)? else {
            return Ok(signed_out(true));
        };
        let tokens = if tokens.expires_at <= now_unix() + 60 {
            match refresh(&client, tokens) {
                Ok(fresh) => fresh,
                Err(e) if e.kind == "auth" => return Ok(signed_out(true)),
                Err(e) => return Err(e),
            }
        } else {
            tokens
        };
        match client.session_info(&tokens) {
            Ok(info) => Ok(info),
            Err(CommentsError::Auth(_)) => {
                let _ = vault::clear();
                Ok(signed_out(true))
            }
            Err(e) => Err(e.into()),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_sign_up(
    email: String,
    username: String,
    password: String,
) -> Res<SignUpResult> {
    blocking(move || {
        let _guard = lock(&AUTH_LOCK);
        let client = client()?;
        let outcome = client.sign_up(&email, &username, &password)?;
        if let Some(tokens) = &outcome.tokens {
            save_tokens(&client, tokens)?;
        }
        Ok(outcome.result)
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_sign_in(identifier: String, password: String) -> Res<SessionInfo> {
    blocking(move || {
        let _guard = lock(&AUTH_LOCK);
        let client = client()?;
        let tokens = client.sign_in(&identifier, &password)?;
        let info = client.session_info(&tokens)?;
        save_tokens(&client, &tokens)?;
        Ok(info)
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_sign_out() -> Res<()> {
    blocking(|| {
        let _guard = lock(&AUTH_LOCK);
        let loaded = vault::load();
        if let Ok(Some(stored)) = &loaded
            && let Ok(cfg) = CommentsConfig::load(&paths::data_home())
            && let Ok(client) = CommentsClient::new(cfg)
            && stored.project_url == client.config().url
        {
            let _ = client.sign_out(&stored.tokens.access_token);
        }
        let _ = vault::clear();
        loaded?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_totp_enroll_start() -> Res<TotpEnroll> {
    blocking(|| {
        with_auth(|client, tokens| client.totp_enroll_start(&tokens.access_token, "aVIary"))
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_totp_enroll_verify(
    factor_id: String,
    code: String,
) -> Res<SessionInfo> {
    blocking(move || totp_finish(factor_id, code)).await
}

#[tauri::command]
pub(crate) async fn comments_totp_challenge_verify(
    factor_id: String,
    code: String,
) -> Res<SessionInfo> {
    blocking(move || totp_finish(factor_id, code)).await
}

#[tauri::command]
pub(crate) async fn comments_list(
    topic: String,
    before: Option<CommentCursor>,
    limit: Option<usize>,
) -> Res<CommentPage> {
    blocking(move || {
        let client = client()?;
        client.list(&topic, before.as_ref(), limit).map_err(UiError::from)
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_add(topic: String, body: String) -> Res<Comment> {
    blocking(move || with_auth(|client, tokens| client.add(&tokens.access_token, &topic, &body)))
        .await
}

#[tauri::command]
pub(crate) async fn comments_edit(id: String, body: String) -> Res<Comment> {
    blocking(move || {
        with_auth(|client, tokens| client.edit(&tokens.access_token, &id, &body))
    })
    .await
}

#[tauri::command]
pub(crate) async fn comments_delete(id: String) -> Res<()> {
    blocking(move || with_auth(|client, tokens| client.delete(&tokens.access_token, &id))).await
}

#[tauri::command]
pub(crate) async fn comments_report(id: String, reason: String, note: Option<String>) -> Res<()> {
    blocking(move || {
        with_auth(|client, tokens| {
            client.report(&tokens.access_token, &id, &reason, note.as_deref())
        })
    })
    .await
}
