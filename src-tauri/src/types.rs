use serde::{Deserialize, Serialize};

/// Typed error returned to the frontend as a rejected promise.
/// Serializes as { code, message } with one of the CONTRACT.md codes:
/// invalid_input, invalid_code, not_found, keychain_unavailable, not_ready.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineError {
    pub code: String,
    pub message: String,
}

impl EngineError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }
    pub fn invalid_code(message: impl Into<String>) -> Self {
        Self::new("invalid_code", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
    pub fn keychain_unavailable(message: impl Into<String>) -> Self {
        Self::new("keychain_unavailable", message)
    }
    pub fn not_ready(message: impl Into<String>) -> Self {
        Self::new("not_ready", message)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EngineError {}

pub type EngineResult<T> = Result<T, EngineError>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthState {
    #[default]
    WaitCredentials,
    WaitPhone,
    WaitCode {
        #[serde(rename = "phoneMasked")]
        phone_masked: String,
        #[serde(rename = "resendInSec")]
        resend_in_sec: u32,
        #[serde(rename = "codeType")]
        code_type: String,
        #[serde(rename = "codeLength")]
        code_length: u32,
    },
    WaitPassword,
    Ready,
    LoggingOut,
    Closed,
}

impl AuthState {
    pub fn kind_str(&self) -> &'static str {
        match self {
            AuthState::WaitCredentials => "wait_credentials",
            AuthState::WaitPhone => "wait_phone",
            AuthState::WaitCode { .. } => "wait_code",
            AuthState::WaitPassword => "wait_password",
            AuthState::Ready => "ready",
            AuthState::LoggingOut => "logging_out",
            AuthState::Closed => "closed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub kind: String,
    pub label: String,
    pub spike: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialsResponse {
    pub has_credentials: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogoutResponse {
    pub wiped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResponse {
    pub deleted_id: String,
}

/// Internal outcome of a delete before mapping to the IPC response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteOutcome {
    pub deleted_id: String,
    pub chat_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadStartResponse {
    pub transfer_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub display_name: String,
    pub phone_masked: Option<String>,
    pub unread: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogSummary {
    pub chat_id: String,
    pub title: String,
    pub kind: String,
    pub hue: u32,
    pub last_text: String,
    pub last_at: i64,
    pub last_from_me: bool,
    pub last_read: bool,
    pub unread: u32,
    pub pinned: bool,
    pub muted: bool,
    pub archived: bool,
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub kind: String,
    pub label: Option<String>,
    pub duration_sec: Option<u32>,
    /// TDLib file id (cast from tdlib-rs i32) when the media has a real
    /// downloadable file. MockEngine messages leave this as None.
    pub file_id: Option<i64>,
    /// Best-known byte size for that file (exact size, else expected size).
    pub file_size: Option<i64>,
}

impl Media {
    pub fn none() -> Self {
        Self {
            kind: "none".to_string(),
            label: None,
            duration_sec: None,
            file_id: None,
            file_size: None,
        }
    }
    pub fn photo(label: impl Into<String>) -> Self {
        Self {
            kind: "photo".to_string(),
            label: Some(label.into()),
            duration_sec: None,
            file_id: None,
            file_size: None,
        }
    }
    pub fn video(label: impl Into<String>, duration_sec: u32) -> Self {
        Self {
            kind: "video".to_string(),
            label: Some(label.into()),
            duration_sec: Some(duration_sec),
            file_id: None,
            file_size: None,
        }
    }
    pub fn voice(label: impl Into<String>, duration_sec: u32) -> Self {
        Self {
            kind: "voice".to_string(),
            label: Some(label.into()),
            duration_sec: Some(duration_sec),
            file_id: None,
            file_size: None,
        }
    }
    pub fn file(label: impl Into<String>) -> Self {
        Self {
            kind: "file".to_string(),
            label: Some(label.into()),
            duration_sec: None,
            file_id: None,
            file_size: None,
        }
    }
    /// Attach the TDLib file identity extracted from a real message's media.
    /// The file_size argument is the best-known size (exact when known, else
    /// expected).
    pub fn with_file(mut self, file_id: i64, file_size: Option<i64>) -> Self {
        self.file_id = Some(file_id);
        self.file_size = file_size;
        self
    }
}

/// One upload.getFile part: the bytes in [offset, offset+limit) plus the
/// file's total length. Both engines return the same shape so the connector
/// handler is engine-agnostic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSlice {
    pub bytes: Vec<u8>,
    pub total_size: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub chat_id: String,
    pub author: String,
    pub from_me: bool,
    pub text: String,
    pub at: i64,
    pub reply_to_id: Option<String>,
    pub edited: bool,
    pub reactions: Vec<Reaction>,
    pub media: Media,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub message_id: String,
    pub chat_id: String,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub text_size: u32,
    pub enter_to_send: bool,
    pub downloads_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            text_size: 16,
            enter_to_send: true,
            downloads_dir: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub theme: Option<String>,
    pub text_size: Option<u32>,
    pub enter_to_send: Option<bool>,
    pub downloads_dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRemove {
    pub chat_id: String,
    pub message_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub transfer_id: String,
    pub message_id: String,
    pub percent: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadTotals {
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionState {
    pub online: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineEvent {
    pub seq: u64,
    pub account_id: String,
    pub kind: String,
    pub data: serde_json::Value,
}

/// On-disk shape of settings.json: plain Settings plus auth kind and a
/// hasCredentials flag. Secret values are never written to this file (D9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub settings: Settings,
    pub auth_kind: String,
    pub has_credentials: bool,
}
