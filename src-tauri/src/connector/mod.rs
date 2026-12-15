//! Rust connector registry (batch 1): TL method dispatch onto the Engine trait.
//!
//! Web K (pinned snapshot, layer 233) calls ApiManager.invokeApi(method, params);
//! the C3 fake networker forwards that verbatim to the tl_invoke Tauri command,
//! which lands here. dispatch() looks the method up in the static REGISTRY
//! table and runs its handler, which translates params to Engine calls and
//! synthesises a TL-shaped JSON result matching webk/src/layer.d.ts.
//!
//! Batch 1 methods (8): auth.sendCode, auth.signIn, account.getPassword,
//! messages.getDialogs, messages.getHistory, messages.sendMessage,
//! users.getUsers, messages.readHistory. C4 adds 3 (11 total):
//! updates.getState, contacts.getContacts, account.getContentSettings.
//! C4-open adds 9 (20 total): help.getConfig, help.getAppConfig,
//! messages.getAvailableReactions, messages.getTopReactions,
//! messages.getRecentReactions, users.getFullUser,
//! channels.getFullChannel, messages.getFullChat,
//! messages.getPeerSettings (the dialog-open awaited set).
//! Forge fix adds 4 (24 total): auth.checkPassword,
//! updates.getDifference, updates.getChannelDifference and its
//! channels.getDifference alias (Web K invokes the updates.* name,
//! apiUpdatesManager.ts:543; the channels.* row is the spec shorthand).
//! Media slice adds 1 (26 total): upload.getFile (downloadFile + part read).
//!
//! Error shape (picked, see RpcError): a rejected tl_invoke serialises as
//! {error_code, error_message, code, type, message}. error_code/error_message
//! are the raw TL rpc_error field names read at webk networker.ts (type is
//! the first token of error_message, code is error_code); code/type/message
//! are the ApiError fields invokeApi surfaces (CONNECTOR-SEAM.md section 2 and
//! section 10.2: ApiErrorJson {code, type, message}). Emitting all five keys
//! serves both readers without the C3 shim having to remap.
//!
//! Unknown methods return 400 METHOD_NOT_IMPLEMENTED. They must never return
//! 303 (invokeApi would migrate DC), another-DC 401 (authorisation export /
//! import round-trip), 420 (flood pause + retry) or 500 (backoff retry):
//! those codes trigger retry/DC branches in invokeApi and would loop against
//! a stub. The one deliberate non-400 is auth.signIn on a NON-mock engine
//! returning 401 SESSION_PASSWORD_NEEDED after a correct code (the real
//! TL signal that routes Web K to its password card); on the mock engine
//! a correct code returns auth.authorization directly (forge spec).

pub mod builders;
pub mod handlers;

use crate::engine::Engine;
use crate::types::EngineError;
use serde::ser::{SerializeMap, Serializer};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// TL layer of the pinned Web K snapshot (webk/src/lib/mtproto/schema.ts
/// tail: "layer":233). Bump together with the Web K pin (CONNECTOR-PLAN.md).
pub const TL_LAYER: u32 = 233;

/// Typed RPC error returned to the frontend as a rejected tl_invoke promise.
/// Serializes with both error shapes (see module docs): raw TL
/// {error_code, error_message} plus ApiError {code, type, message}, where
/// type is the first whitespace-separated token of message. The token is
/// always a SCREAMING_SNAKE TL-style name (e.g. METHOD_NOT_IMPLEMENTED,
/// PHONE_CODE_INVALID, SESSION_PASSWORD_NEEDED).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: u32,
    pub message: String,
}

/// Truncate an error echo to 64 chars (forge spec): error details may
/// carry engine/input echoes, and the wire message must stay bounded.
/// Char-based so UTF-8 is never split; the leading TL token (the part
/// Web K branches on) is far shorter than the bound.
fn trunc64(text: &str) -> String {
    text.chars().take(64).collect()
}

impl RpcError {
    pub fn new(code: u32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: trunc64(&message.into()),
        }
    }

    /// 400 with a bare SCREAMING_SNAKE token as the whole message.
    pub fn bad_request(token: &str) -> Self {
        Self::new(400, token.to_string())
    }

    /// 400 whose message is "{token} {detail}". The detail stays after the
    /// token so error_type() (first token) is still exactly the token.
    pub fn bad_request_detail(token: &str, detail: impl fmt::Display) -> Self {
        Self::new(400, format!("{token} {detail}"))
    }

    /// First token of message: the TL error type Web K branches on.
    pub fn error_type(&self) -> &str {
        self.message
            .split_whitespace()
            .next()
            .unwrap_or("UNKNOWN_ERROR")
    }
}

impl serde::Serialize for RpcError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(5))?;
        map.serialize_entry("error_code", &self.code)?;
        map.serialize_entry("error_message", &self.message)?;
        map.serialize_entry("code", &self.code)?;
        map.serialize_entry("type", self.error_type())?;
        map.serialize_entry("message", &self.message)?;
        map.end()
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

/// Map an EngineError onto a TL-shaped RpcError. Engine codes are internal
/// (CONTRACT.md shapes); the connector must only emit TL-style tokens.
/// token_override wins for not_found (the caller knows which field it was).
pub(crate) fn map_engine_error(err: EngineError, token_override: Option<&str>) -> RpcError {
    let detail = err.message.clone();
    match err.code.as_str() {
        "invalid_code" => RpcError::bad_request_detail("PHONE_CODE_INVALID", "invalid login code"),
        "not_found" => RpcError::bad_request_detail(token_override.unwrap_or("NOT_FOUND"), detail),
        "invalid_input" => {
            RpcError::bad_request_detail(token_override.unwrap_or("INVALID_PARAMS"), detail)
        }
        // Forge spec: never echo the engine detail here (it can carry
        // store paths); the message is the fixed generic string.
        "keychain_unavailable" => {
            RpcError::bad_request_detail("KEYCHAIN_UNAVAILABLE", "keychain unavailable")
        }
        "not_ready" => RpcError::bad_request_detail("AUTH_NOT_READY", detail),
        _ => RpcError::bad_request_detail(token_override.unwrap_or("INVALID_PARAMS"), detail),
    }
}

/// Handler signature for one registry row: TL params in, TL JSON out.
pub type Handler = fn(&dyn Engine, &serde_json::Value) -> Result<serde_json::Value, RpcError>;

/// Data-driven registry: TL method name -> handler. One row per method the
/// connector implements; everything else is METHOD_NOT_IMPLEMENTED (400).
pub static REGISTRY: &[(&str, Handler)] = &[
    ("auth.sendCode", handlers::auth_send_code),
    ("auth.signIn", handlers::auth_sign_in),
    ("auth.checkPassword", handlers::auth_check_password),
    ("auth.exportLoginToken", handlers::auth_export_login_token),
    ("account.getPassword", handlers::account_get_password),
    ("messages.getDialogs", handlers::messages_get_dialogs),
    ("messages.getHistory", handlers::messages_get_history),
    ("messages.sendMessage", handlers::messages_send_message),
    ("users.getUsers", handlers::users_get_users),
    ("messages.readHistory", handlers::messages_read_history),
    ("updates.getState", handlers::updates_get_state),
    ("updates.getDifference", handlers::updates_get_difference),
    (
        "updates.getChannelDifference",
        handlers::updates_get_channel_difference,
    ),
    (
        "channels.getDifference",
        handlers::updates_get_channel_difference,
    ),
    ("contacts.getContacts", handlers::contacts_get_contacts),
    (
        "account.getContentSettings",
        handlers::account_get_content_settings,
    ),
    // C4-open (dialog-open blocker trace): methods Web K awaits while
    // opening a chat (Chat.prepareFinishPeerChange -> input/topbar
    // finishPeerChange) or in the reactions/send paths around it.
    ("help.getConfig", handlers::help_get_config),
    ("help.getAppConfig", handlers::help_get_app_config),
    (
        "messages.getAvailableReactions",
        handlers::messages_get_available_reactions,
    ),
    ("messages.getTopReactions", handlers::messages_get_top_reactions),
    (
        "messages.getRecentReactions",
        handlers::messages_get_recent_reactions,
    ),
    ("users.getFullUser", handlers::users_get_full_user),
    ("channels.getFullChannel", handlers::channels_get_full_channel),
    ("messages.getFullChat", handlers::messages_get_full_chat),
    ("messages.getPeerSettings", handlers::messages_get_peer_settings),
    // Media bytes: upload.getFile parts served from the engine's file_slice.
    ("upload.getFile", handlers::upload_get_file),
];

/// Method names in REGISTRY order (used by tests to require a fixture each).
pub fn registered_methods() -> Vec<&'static str> {
    REGISTRY.iter().map(|(name, _)| *name).collect()
}

/// Dispatch one TL call. Null params are normalised to {} (Web K omits
/// params for parameterless methods). Unknown method -> 400
/// METHOD_NOT_IMPLEMENTED, never a retry-triggering code (see module docs).
pub fn dispatch(
    engine: &dyn Engine,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, RpcError> {
    let params = if params.is_null() {
        serde_json::json!({})
    } else {
        params
    };
    for (name, handler) in REGISTRY {
        if *name == method {
            return handler(engine, &params);
        }
    }
    Err(RpcError::new(
        400,
        format!("METHOD_NOT_IMPLEMENTED method {method} is not implemented by the connector"),
    ))
}

/// Connector pts and seq counters (forge spec: SEPARATE counters).
/// pts advances on sendMessage and readHistory (affectedMessages) and is
/// bumped to a getDifference request pts ahead of it; seq advances only
/// on sendMessage (the Updates envelope seq). Both start at 0, so the
/// first bump returns 1. apiUpdatesManager tracks them independently
/// (pts gaps park updates for getDifference, seq gaps likewise), so
/// sharing one counter would corrupt both sequences.
static PTS: AtomicU64 = AtomicU64::new(0);
static SEQ: AtomicU64 = AtomicU64::new(0);

/// sendMessage: pts += 1 and seq += 1, returning (pts, seq).
pub(crate) fn bump_pts_and_seq() -> (u64, u64) {
    let pts = PTS.fetch_add(1, Ordering::SeqCst) + 1;
    let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    (pts, seq)
}

/// readHistory/affectedMessages: pts += 1 only, seq untouched.
pub(crate) fn bump_pts() -> u64 {
    PTS.fetch_add(1, Ordering::SeqCst) + 1
}

pub(crate) fn current_pts() -> u64 {
    PTS.load(Ordering::SeqCst)
}

pub(crate) fn current_seq() -> u64 {
    SEQ.load(Ordering::SeqCst)
}

/// getDifference intermediate state: pts = max(req, current), with the
/// counter bumped to req when req is ahead (never moves backwards).
pub(crate) fn bump_pts_to_at_least(req: u64) -> u64 {
    let prev = PTS.fetch_max(req, Ordering::SeqCst);
    prev.max(req)
}

#[cfg(test)]
pub(crate) fn reset_seq_for_tests() {
    PTS.store(0, Ordering::SeqCst);
    SEQ.store(0, Ordering::SeqCst);
}

#[cfg(test)]
mod tests;
