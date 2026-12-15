//! Real TDLib engine behind the Engine trait. Replaces MockEngine unless
//! TELEGRAM_ENGINE=mock. tdlib-rs generated async functions do the talking;
//! a receiver thread folds TDLib updates into the caches the synchronous
//! trait reads. Nothing auth-related is ever fabricated: phone codes, QR
//! links, and session state all come from Telegram via TDLib.

use crate::engine::{
    load_persisted, mask_phone, validate_api_hash, validate_api_id, validate_phone, ACCOUNT_ID,
    Engine,
};
use crate::secrets::{KeyringSecretStore, SecretStore, SECRET_API_HASH, SECRET_API_ID};
use crate::types::{
    AccountSummary, AuthState, CredentialsResponse, DeleteOutcome, DialogSummary,
    DownloadStartResponse, EngineError, EngineInfo, EngineResult, FileSlice, LogoutResponse, Media,
    Message as EngineMessage, OkResponse, PersistedState, Reaction, SearchResult, Settings,
    SettingsPatch,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tdlib_rs::{enums, functions, types as tt};

const QR_LINK_FRESH: Duration = Duration::from_secs(15);
const STATE_WAIT: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Inner {
    auth: AuthState,
    qr_link: Option<String>,
    qr_link_at: Option<Instant>,
    phone_masked: Option<String>,
    has_credentials: bool,
    self_name: Option<String>,
    self_phone: Option<String>,
    self_user_id: Option<i64>,
    dialogs: Vec<DialogSummary>,
    messages: HashMap<String, Vec<EngineMessage>>,
    users: HashMap<i64, String>,
    settings: Settings,
    creds: Option<(String, String)>,
    auth_seen: bool,
    /// Bumped whenever a client is (re)started. The receiver snapshots it
    /// before receive and rechecks it under the Inner lock before applying,
    /// so an update captured before a restart can never land on a new client.
    epoch: u64,
}

pub struct TdlibEngine {
    secrets: Arc<dyn SecretStore>,
    settings_path: Option<PathBuf>,
    db_dir: PathBuf,
    inner: Arc<Mutex<Inner>>,
    client_id: Arc<Mutex<Option<i32>>>,
    receiver_started: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    handle: tokio::runtime::Handle,
    _runtime: tokio::runtime::Runtime,
}

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn io_engine_error(err: std::io::Error) -> EngineError {
    EngineError::invalid_input(format!("local storage error: {err}"))
}

/// Pure credential normalisation: both halves are stored and returned
/// trimmed, so the hash passed to TDLib this run matches the keychain copy.
fn trim_credentials(id: &str, hash: &str) -> Option<(String, String)> {
    let id = id.trim();
    let hash = hash.trim();
    if id.is_empty() || hash.is_empty() {
        None
    } else {
        Some((id.to_string(), hash.to_string()))
    }
}

/// Pure receiver filter. An update applies only when it was received in the
/// current restart epoch AND the current client is the one it came from.
fn should_apply(
    epoch_at_receive: u64,
    current_epoch: u64,
    cid: i32,
    current_client: Option<i32>,
) -> bool {
    epoch_at_receive == current_epoch && current_client == Some(cid)
}

/// Map TDLib's AuthenticationCodeType onto the TL sentCodeType wire name
/// and the code length it reports (0 when the variant carries no length).
fn code_type_wire(kind: &enums::AuthenticationCodeType) -> (String, u32) {
    use enums::AuthenticationCodeType as T;
    match kind {
        // A private Telegram message is the modern "app" code route.
        T::TelegramMessage(v) => ("app".to_string(), v.length.max(0) as u32),
        T::Sms(v) => ("sms".to_string(), v.length.max(0) as u32),
        T::SmsWord(_) | T::SmsPhrase(_) => ("sms".to_string(), 0),
        T::Call(v) => ("call".to_string(), v.length.max(0) as u32),
        T::FlashCall(_) => ("flash_call".to_string(), 0),
        T::MissedCall(v) => ("call".to_string(), v.length.max(0) as u32),
        T::Fragment(v) => ("fragment_sms".to_string(), v.length.max(0) as u32),
        T::FirebaseAndroid(v) => ("sms".to_string(), v.length.max(0) as u32),
        T::FirebaseIos(v) => ("sms".to_string(), v.length.max(0) as u32),
    }
}

/// Pure bounds for one local file slice. Clamped to the file's real length;
/// an offset at or past EOF yields an empty range. limit is validated by
/// the caller (the trait rejects non-positive limits).
fn slice_bounds(file_len: i64, offset: i64, limit: i64) -> (i64, i64) {
    let file_len = file_len.max(0);
    let start = offset.min(file_len);
    let end = offset.saturating_add(limit).min(file_len);
    (start, end)
}

impl TdlibEngine {
    pub fn new(settings_path: Option<PathBuf>, db_dir: PathBuf) -> Self {
        Self::build(
            Arc::new(KeyringSecretStore::new()),
            settings_path,
            db_dir,
        )
    }

    pub fn with_secret_store(
        secrets: Arc<dyn SecretStore>,
        settings_path: Option<PathBuf>,
        db_dir: PathBuf,
    ) -> Self {
        Self::build(secrets, settings_path, db_dir)
    }

    fn build(
        secrets: Arc<dyn SecretStore>,
        settings_path: Option<PathBuf>,
        db_dir: PathBuf,
    ) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime for tdlib engine");
        let handle = runtime.handle().clone();
        let (settings, _persisted_auth, _persisted_creds) = match &settings_path {
            Some(path) => load_persisted(path),
            None => (Settings::default(), AuthState::WaitCredentials, false),
        };
        let engine = Self {
            secrets,
            settings_path,
            db_dir,
            inner: Arc::new(Mutex::new(Inner {
                settings,
                ..Default::default()
            })),
            client_id: Arc::new(Mutex::new(None)),
            receiver_started: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicBool::new(false)),
            handle,
            _runtime: runtime,
        };
        // Credential precedence: env seed first (stored to the keychain on
        // first use, so it can replace an older build stored pair), then
        // keychain. With neither, the connector handlers bootstrap from
        // the api_id/api_hash Web K sends in auth params.
        if let Some((api_id, api_hash)) = engine.resolve_credentials() {
            if engine.start_client(&api_id, &api_hash).is_ok() {
                engine.inner.lock().unwrap_or_else(|p| p.into_inner()).has_credentials = true;
                engine.clean_stale_prelogin();
            }
        }
        engine
    }

    fn resolve_credentials(&self) -> Option<(String, String)> {
        let env_pair = (
            std::env::var("TELEGRAM_API_ID").ok(),
            std::env::var("TELEGRAM_API_HASH").ok(),
        );
        if let (Some(id), Some(hash)) = env_pair {
            if let Some((id, hash)) = trim_credentials(&id, &hash) {
                let _ = self.secrets.set(SECRET_API_ID, &id);
                let _ = self.secrets.set(SECRET_API_HASH, &hash);
                return Some((id, hash));
            }
        }
        let from_keychain = (
            self.secrets.get(SECRET_API_ID).ok().flatten(),
            self.secrets.get(SECRET_API_HASH).ok().flatten(),
        );
        if let (Some(id), Some(hash)) = from_keychain {
            if !id.trim().is_empty() && !hash.trim().is_empty() {
                if id.trim() == "1234567" && hash.trim() == "0123456789abcdef0123456789abcdef" {
                    let _ = self.secrets.delete(SECRET_API_ID);
                    let _ = self.secrets.delete(SECRET_API_HASH);
                    return None;
                }
                return Some((id, hash));
            }
        }
        None
    }

    fn db_key(&self) -> String {
        if let Ok(Some(existing)) = self.secrets.get("tdlib_db_key") {
            if !existing.trim().is_empty() {
                return existing;
            }
        }
        let mut bytes = [0u8; 32];
        let filled = std::fs::File::open("/dev/urandom")
            .and_then(|f| {
                use std::io::Read;
                f.take(32).read_exact(&mut bytes)
            })
            .is_ok();
        if !filled {
            let mut x = (now_sec() as u64) ^ ((std::process::id() as u64) << 32) ^ 0x9E3779B97F4A7C15;
            for b in bytes.iter_mut() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = (x >> 56) as u8;
            }
        }
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let _ = self.secrets.set("tdlib_db_key", &hex);
        hex
    }

    fn run<T>(
        &self,
        fut: impl std::future::Future<Output = Result<T, tt::Error>>,
    ) -> EngineResult<T> {
        self.handle
            .block_on(fut)
            .map_err(|err| EngineError::invalid_input(err.message))
    }

    fn ensure_client(&self) -> EngineResult<i32> {
        (*self.client_id.lock().unwrap_or_else(|p| p.into_inner()))
            .ok_or_else(|| EngineError::not_ready("set api credentials first"))
    }

    fn ensure_ready(&self) -> EngineResult<i32> {
        let client_id = self.ensure_client()?;
        if self.auth_state_get()? != AuthState::Ready {
            return Err(EngineError::not_ready("telegram login is not complete"));
        }
        Ok(client_id)
    }

    fn wait_for_auth(&self, pred: impl Fn(&AuthState) -> bool) {
        let deadline = Instant::now() + STATE_WAIT;
        while Instant::now() < deadline {
            if let Ok(state) = self.auth_state_get() {
                if pred(&state) {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn persist(&self) -> EngineResult<()> {
        let Some(path) = &self.settings_path else {
            return Ok(());
        };
        let persisted = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            PersistedState {
                settings: inner.settings.clone(),
                auth_kind: inner.auth.kind_str().to_string(),
                has_credentials: inner.has_credentials,
            }
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_engine_error)?;
        }
        let text = serde_json::to_string_pretty(&persisted)
            .map_err(|err| EngineError::invalid_input(format!("settings encode failed: {err}")))?;
        std::fs::write(path, text).map_err(io_engine_error)
    }

    fn start_client(&self, api_id: &str, api_hash: &str) -> EngineResult<()> {
        let api_id_i32: i32 = api_id
            .trim()
            .parse()
            .map_err(|_| EngineError::invalid_input("api_id must be a number"))?;
        let account_dir = self.db_dir.join(ACCOUNT_ID);
        let files_dir = self.db_dir.join("files");
        std::fs::create_dir_all(&account_dir).map_err(io_engine_error)?;
        std::fs::create_dir_all(&files_dir).map_err(io_engine_error)?;
        let client_id = tdlib_rs::create_client();
        // Invalidate every update captured under the previous client and
        // clear the startup-clean sentinel before the new client emits any.
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.epoch = inner.epoch.wrapping_add(1);
            inner.auth_seen = false;
            *self.client_id.lock().unwrap_or_else(|p| p.into_inner()) = Some(client_id);
        }
        self.running.store(true, Ordering::SeqCst);
        self.ensure_receiver();
        let result = self.run(functions::set_tdlib_parameters(
            false,
            account_dir.to_string_lossy().into_owned(),
            files_dir.to_string_lossy().into_owned(),
            self.db_key(),
            true,
            true,
            true,
            false,
            api_id_i32,
            api_hash.to_string(),
            "en".into(),
            "telegram-rust-desktop".into(),
            String::new(),
            env!("CARGO_PKG_VERSION").into(),
            client_id,
        ));
        match result {
            Ok(()) => {
                let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                if inner.auth == AuthState::WaitCredentials {
                    inner.auth = AuthState::WaitPhone;
                }
                inner.creds = Some((api_id.to_string(), api_hash.to_string()));
                inner.has_credentials = true;
                Ok(())
            }
            Err(err) => {
                *self.client_id.lock().unwrap_or_else(|p| p.into_inner()) = None;
                Err(err)
            }
        }
    }

    // One receiver thread for the engine lifetime: tdlib_rs::receive is
    // global across clients, so per-client threads would steal each
    // other's updates. An update is applied only when both the restart
    // epoch and the client id still match at apply time, so a restart
    // cannot let a stale auth state land on the fresh client.
    fn ensure_receiver(&self) {
        if self.receiver_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = self.inner.clone();
        let clients = self.client_id.clone();
        let running = self.running.clone();
        let receiver_started = self.receiver_started.clone();
        std::thread::spawn(move || {
            while running.load(Ordering::SeqCst) {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let epoch_at_receive = inner
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .epoch;
                    if let Some((update, cid)) = tdlib_rs::receive() {
                        let mut guard = inner
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        let current = *clients
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if should_apply(epoch_at_receive, guard.epoch, cid, current) {
                            handle_update(&mut guard, &update);
                        }
                    }
                }));
                if result.is_err() {
                    // Fixed message only: an update payload can carry auth
                    // data, so it is never logged.
                    eprintln!("[tdlib] receiver dropped an update after a panic");
                }
            }
            receiver_started.store(false, Ordering::SeqCst);
        });
    }

    // TDLib authorization is single-mode: once a QR link is requested,
    // setAuthenticationPhoneNumber is rejected as unexpected (and QR is
    // rejected mid phone-code). Restarting the client on the same
    // database is the supported switch. A Ready session is never wiped:
    // the guard, epoch bump and client take all happen under one Inner
    // lock, so a receiver-applied Ready cannot slip between check and wipe.
    fn restart_client(&self) -> EngineResult<i32> {
        let (api_id, api_hash, old) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.auth == AuthState::Ready {
                return self.ensure_client();
            }
            let (api_id, api_hash) = inner
                .creds
                .clone()
                .ok_or_else(|| EngineError::not_ready("set api credentials first"))?;
            inner.epoch = inner.epoch.wrapping_add(1);
            inner.auth_seen = false;
            inner.auth = AuthState::WaitCredentials;
            inner.qr_link = None;
            inner.qr_link_at = None;
            // Lock order everywhere is Inner first, then client_id.
            let old = self
                .client_id
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            (api_id, api_hash, old)
        };
        if let Some(old) = old {
            let _ = self.run(functions::close(old));
            std::thread::sleep(Duration::from_millis(300));
        }
        // Same-database restart restores the old authorization mode from
        // the binlog, so the switch still rejects the other route. The
        // database only holds pre-login state here, so wiping it is safe
        // and deterministic -- but it must really be gone before a new
        // client is allowed to reopen it.
        let account_dir = self.db_dir.join(ACCOUNT_ID);
        for _ in 0..10 {
            if !account_dir.exists() {
                break;
            }
            let _ = std::fs::remove_dir_all(&account_dir);
            std::thread::sleep(Duration::from_millis(200));
        }
        if account_dir.exists() {
            return Err(EngineError::invalid_input(
                "could not clear the local login database; please reopen the app and try again",
            ));
        }
        self.start_client(&api_id, &api_hash)?;
        self.wait_for_auth(|state| *state != AuthState::WaitCredentials);
        self.ensure_client()
    }

    fn fetch_dialogs(
        &self,
        list: enums::ChatList,
        client_id: i32,
    ) -> EngineResult<Vec<DialogSummary>> {
        let mut ids: Vec<i64> = Vec::new();
        for limit in [100, 300, 1000] {
            let response = self.run(functions::get_chats(Some(list.clone()), limit, client_id))?;
            match response {
                enums::Chats::Chats(chats) => {
                    ids = chats.chat_ids;
                    if (ids.len() as i32) < limit {
                        break;
                    }
                }
                _ => break,
            }
        }
        let mut chats: Vec<tt::Chat> = Vec::new();
        for id in &ids {
            if let Ok(enums::Chat::Chat(chat)) = self.run(functions::get_chat(*id, client_id)) {
                chats.push(chat);
            }
        }
        let last_messages: Vec<tt::Message> = chats
            .iter()
            .filter_map(|c| c.last_message.clone())
            .collect();
        self.resolve_authors(&last_messages);
        let (users, titles, self_id) = self.snapshot_names();
        Ok(chats
            .iter()
            .map(|c| map_dialog(c, &users, &titles, self_id))
            .collect())
    }

    // A previous app quit mid-login leaves a restored pre-login state in
    // the database (password wait after a confirmed QR, or a stale QR
    // link). Web K always starts at its sign-in card, so that state only
    // strands the user: the QR card bounces straight to the password
    // card before anything paints. Restart once on a wiped database;
    // a Ready session (the valuable restore) is never touched, and a
    // phone code still in flight (WaitCode) is left alone.
    fn clean_stale_prelogin(&self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let (auth, seen, qr_link) = {
                let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                (
                    inner.auth.clone(),
                    inner.auth_seen,
                    inner.qr_link.clone(),
                )
            };
            if is_stale_prelogin(&auth, seen, qr_link.as_deref()) {
                let _ = self.restart_client();
                return;
            }
            if seen && auth != AuthState::WaitCredentials {
                return;
            }
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn refresh_self(&self) {
        let Ok(client_id) = self.ensure_client() else {
            return;
        };
        if let Ok(enums::User::User(user)) = self.run(functions::get_me(client_id)) {
            let name = name_of_user(&user);
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.self_user_id = Some(user.id);
            if !name.is_empty() {
                inner.self_name = Some(name.clone());
            }
            if !user.phone_number.trim().is_empty() {
                inner.self_phone = Some(user.phone_number.clone());
            }
            inner.users.insert(user.id, name);
        }
    }

    fn user_name(&self, user_id: i64) -> String {
        if let Some(name) = self.inner.lock().unwrap_or_else(|p| p.into_inner()).users.get(&user_id).cloned() {
            return name;
        }
        if let Ok(client_id) = self.ensure_client() {
            if let Ok(enums::User::User(user)) = self.run(functions::get_user(user_id, client_id))
            {
                let name = name_of_user(&user);
                self.inner.lock().unwrap_or_else(|p| p.into_inner()).users.insert(user_id, name.clone());
                return name;
            }
        }
        format!("User {user_id}")
    }

    fn resolve_authors(&self, messages: &[tt::Message]) {
        let mut missing: Vec<i64> = Vec::new();
        {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            for msg in messages {
                if let enums::MessageSender::User(sender) = &msg.sender_id {
                    if !inner.users.contains_key(&sender.user_id)
                        && !missing.contains(&sender.user_id)
                    {
                        missing.push(sender.user_id);
                    }
                }
            }
        }
        for user_id in missing.into_iter().take(50) {
            let _ = self.user_name(user_id);
        }
    }

    fn snapshot_names(&self) -> (HashMap<i64, String>, HashMap<i64, String>, Option<i64>) {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut titles: HashMap<i64, String> = HashMap::new();
        for dialog in &inner.dialogs {
            if let Ok(chat_id) = dialog.chat_id.parse::<i64>() {
                titles.insert(chat_id, dialog.title.clone());
            }
        }
        (inner.users.clone(), titles, inner.self_user_id)
    }

    fn cache_messages(&self, chat_id: &str, incoming: Vec<EngineMessage>) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let entry = inner.messages.entry(chat_id.to_string()).or_default();
        for msg in incoming {
            match entry.iter_mut().find(|existing| existing.id == msg.id) {
                Some(slot) => *slot = msg,
                None => entry.push(msg),
            }
        }
        entry.sort_by_key(|m| (m.at, parse_engine_message_id(&m.id).map(|(_, id)| id).unwrap_or(0)));
    }
}

fn handle_update(inner: &mut Inner, update: &enums::Update) {
    match update {
        enums::Update::AuthorizationState(u) => apply_auth_state(inner, &u.authorization_state),
        enums::Update::NewMessage(u) => {
            let mapped = map_message_snapshot(&u.message, inner);
            cache_message_snapshot(inner, &mapped);
            touch_dialog_from_message(inner, &mapped);
        }
        enums::Update::MessageEdited(u) => {
            // TDLib edited updates carry no content; flag the cached row.
            // Fresh text arrives on the next history or dialog load.
            let engine_id = engine_message_id(u.chat_id, u.message_id);
            if let Some(list) = inner.messages.get_mut(&u.chat_id.to_string()) {
                if let Some(m) = list.iter_mut().find(|m| m.id == engine_id) {
                    m.edited = true;
                }
            }
        }
        enums::Update::DeleteMessages(u) => {
            let chat_id = u.chat_id.to_string();
            let ids: Vec<String> = u
                .message_ids
                .iter()
                .map(|id| engine_message_id(u.chat_id, *id))
                .collect();
            if let Some(list) = inner.messages.get_mut(&chat_id) {
                list.retain(|m| !ids.contains(&m.id));
            }
        }
        enums::Update::NewChat(u) => {
            let (users, titles, self_id) = snapshot_from(inner);
            let dialog = map_dialog(&u.chat, &users, &titles, self_id);
            match inner.dialogs.iter_mut().find(|d| d.chat_id == dialog.chat_id) {
                Some(slot) => *slot = dialog,
                None => inner.dialogs.push(dialog),
            }
        }
        enums::Update::ChatTitle(u) => {
            let chat_id = u.chat_id.to_string();
            if let Some(d) = inner.dialogs.iter_mut().find(|d| d.chat_id == chat_id) {
                d.title = u.title.clone();
            }
        }
        enums::Update::ChatLastMessage(u) => {
            if let Some(last) = &u.last_message {
                let mapped = map_message_snapshot(last, inner);
                cache_message_snapshot(inner, &mapped);
                touch_dialog_from_message(inner, &mapped);
            }
        }
        enums::Update::ChatReadInbox(u) => {
            let chat_id = u.chat_id.to_string();
            if let Some(d) = inner.dialogs.iter_mut().find(|d| d.chat_id == chat_id) {
                d.unread = u.unread_count.max(0) as u32;
                d.last_read = u.unread_count <= 0;
            }
        }
        enums::Update::ChatNotificationSettings(u) => {
            let muted = (u.notification_settings.mute_for as i64) > now_sec();
            let chat_id = u.chat_id.to_string();
            if let Some(d) = inner.dialogs.iter_mut().find(|d| d.chat_id == chat_id) {
                d.muted = muted;
            }
        }
        enums::Update::User(u) => {
            let name = name_of_user(&u.user);
            inner.users.insert(u.user.id, name.clone());
            if inner.self_user_id == Some(u.user.id) && !name.is_empty() {
                inner.self_name = Some(name);
            }
        }
        enums::Update::UserStatus(u) => {
            let online = matches!(u.status, enums::UserStatus::Online(_));
            let chat_id = u.user_id.to_string();
            if let Some(d) = inner.dialogs.iter_mut().find(|d| d.chat_id == chat_id) {
                d.online = online;
            }
        }
        _ => {}
    }
}

fn snapshot_from(inner: &Inner) -> (HashMap<i64, String>, HashMap<i64, String>, Option<i64>) {
    let mut titles: HashMap<i64, String> = HashMap::new();
    for dialog in &inner.dialogs {
        if let Ok(chat_id) = dialog.chat_id.parse::<i64>() {
            titles.insert(chat_id, dialog.title.clone());
        }
    }
    (inner.users.clone(), titles, inner.self_user_id)
}

fn map_message_snapshot(msg: &tt::Message, inner: &Inner) -> EngineMessage {
    let (users, titles, self_id) = snapshot_from(inner);
    map_message(msg, &users, &titles, self_id)
}

fn cache_message_snapshot(inner: &mut Inner, mapped: &EngineMessage) {
    let entry = inner.messages.entry(mapped.chat_id.clone()).or_default();
    match entry.iter_mut().find(|existing| existing.id == mapped.id) {
        Some(slot) => *slot = mapped.clone(),
        None => entry.push(mapped.clone()),
    }
    entry.sort_by_key(|m| (m.at, parse_engine_message_id(&m.id).map(|(_, id)| id).unwrap_or(0)));
}

fn touch_dialog_from_message(inner: &mut Inner, mapped: &EngineMessage) {
    if let Some(dialog) = inner.dialogs.iter_mut().find(|d| d.chat_id == mapped.chat_id) {
        dialog.last_text = mapped.text.clone();
        dialog.last_at = mapped.at;
        dialog.last_from_me = mapped.from_me;
        if mapped.from_me {
            dialog.last_read = true;
        }
    }
}

fn apply_auth_state(inner: &mut Inner, state: &enums::AuthorizationState) {
    if !matches!(state, enums::AuthorizationState::WaitTdlibParameters) {
        inner.auth_seen = true;
    }
    match state {
        enums::AuthorizationState::WaitTdlibParameters => {
            if !inner.has_credentials {
                inner.auth = AuthState::WaitCredentials;
            }
        }
        enums::AuthorizationState::WaitPhoneNumber => {
            inner.auth = AuthState::WaitPhone;
            inner.qr_link = None;
            inner.qr_link_at = None;
        }
        enums::AuthorizationState::WaitCode(wait) => {
            let info = &wait.code_info;
            let masked = if info.phone_number.trim().is_empty() {
                inner.phone_masked.clone().unwrap_or_default()
            } else {
                mask_phone(&info.phone_number)
            };
            let (code_type, code_length) = code_type_wire(&info.r#type);
            inner.phone_masked = Some(masked.clone());
            inner.auth = AuthState::WaitCode {
                phone_masked: masked,
                resend_in_sec: info.timeout.max(0) as u32,
                code_type,
                code_length,
            };
            inner.qr_link = None;
            inner.qr_link_at = None;
        }
        enums::AuthorizationState::WaitOtherDeviceConfirmation(wait) => {
            inner.auth = AuthState::WaitPhone;
            inner.qr_link = Some(wait.link.clone());
            inner.qr_link_at = Some(Instant::now());
        }
        enums::AuthorizationState::WaitPassword(_) => {
            inner.auth = AuthState::WaitPassword;
        }
        enums::AuthorizationState::Ready => {
            inner.auth = AuthState::Ready;
            inner.qr_link = None;
            inner.qr_link_at = None;
        }
        enums::AuthorizationState::LoggingOut => {
            inner.auth = AuthState::LoggingOut;
        }
        enums::AuthorizationState::Closing | enums::AuthorizationState::Closed => {
            inner.auth = AuthState::Closed;
        }
        enums::AuthorizationState::WaitEmailAddress(_) => {
            inner.auth = AuthState::WaitPhone;
        }
        enums::AuthorizationState::WaitEmailCode(wait) => {
            inner.auth = AuthState::WaitCode {
                phone_masked: wait.code_info.email_address_pattern.clone(),
                resend_in_sec: 0,
                code_type: "email_code".to_string(),
                code_length: wait.code_info.length.max(0) as u32,
            };
        }
        enums::AuthorizationState::WaitRegistration(_) => {
            inner.auth = AuthState::WaitCode {
                phone_masked: inner.phone_masked.clone().unwrap_or_default(),
                resend_in_sec: 0,
                code_type: "app".to_string(),
                code_length: 0,
            };
        }
        _ => {}
    }
}

pub fn engine_message_id(chat_id: i64, message_id: i64) -> String {
    format!("{chat_id}-m-{message_id}")
}

pub fn parse_engine_message_id(engine_id: &str) -> Option<(i64, i64)> {
    let (chat, mid) = engine_id.rsplit_once("-m-")?;
    Some((chat.parse().ok()?, mid.parse().ok()?))
}

pub fn parse_qr_link_token(link: &str) -> Option<Vec<u8>> {
    let token = link.split("token=").nth(1)?;
    let token = token.split('&').next()?;
    base64url_decode(token)
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    fn value_of(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Some((byte - b'0' + 52) as u32),
            b'-' => Some(62),
            b'_' => Some(63),
            _ => None,
        }
    }
    let mut out: Vec<u8> = Vec::new();
    let mut acc: u32 = 0;
    let mut nbits: u32 = 0;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        acc = (acc << 6) | value_of(byte)?;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    Some(out)
}

fn name_of_user(user: &tt::User) -> String {
    let name = format!("{} {}", user.first_name, user.last_name);
    let name = name.trim();
    if name.is_empty() {
        format!("User {}", user.id)
    } else {
        name.to_string()
    }
}

fn map_dialog(
    chat: &tt::Chat,
    users: &HashMap<i64, String>,
    titles: &HashMap<i64, String>,
    self_user_id: Option<i64>,
) -> DialogSummary {
    let kind = match &chat.r#type {
        enums::ChatType::Private(_) => "user",
        enums::ChatType::BasicGroup(_) => "group",
        enums::ChatType::Supergroup(group) => {
            if group.is_channel {
                "channel"
            } else {
                "group"
            }
        }
        enums::ChatType::Secret(_) => "user",
    };
    let archived = chat
        .positions
        .iter()
        .any(|p| matches!(p.list, enums::ChatList::Archive))
        || chat
            .chat_lists
            .iter()
            .any(|l| matches!(l, enums::ChatList::Archive));
    let pinned = chat
        .positions
        .iter()
        .any(|p| p.is_pinned && matches!(p.list, enums::ChatList::Main));
    let (last_text, last_at, last_from_me, last_read) = match &chat.last_message {
        Some(message) => {
            let mapped = map_message(message, users, titles, self_user_id);
            (
                mapped.text.clone(),
                mapped.at,
                mapped.from_me,
                message.id <= chat.last_read_inbox_message_id,
            )
        }
        None => (String::new(), 0, false, true),
    };
    let mut unread = chat.unread_count.max(0) as u32;
    if chat.is_marked_as_unread && unread == 0 {
        unread = 1;
    }
    DialogSummary {
        chat_id: chat.id.to_string(),
        title: chat.title.clone(),
        kind: kind.to_string(),
        hue: (chat.id.unsigned_abs() % 360) as u32,
        last_text,
        last_at,
        last_from_me,
        last_read,
        unread,
        pinned,
        muted: (chat.notification_settings.mute_for as i64) > now_sec(),
        archived,
        online: false,
    }
}

/// Pure extraction of a media file's identity from a TDLib message content.
/// No client access, so it is unit-testable without a live TDLib login.
/// Returns (file id, best-known size); both None when the content has no file.
pub(crate) fn media_file_ref(content: &enums::MessageContent) -> (Option<i64>, Option<i64>) {
    match content {
        enums::MessageContent::MessagePhoto(c) => c
            .photo
            .sizes
            .iter()
            .max_by_key(|size| size.photo.size.max(size.photo.expected_size))
            .map(|size| file_identity(&size.photo, false))
            .unwrap_or((None, None)),
        enums::MessageContent::MessageVideo(c) => file_identity(&c.video.video, true),
        enums::MessageContent::MessageDocument(c) => file_identity(&c.document.document, false),
        enums::MessageContent::MessageAnimation(c) => file_identity(&c.animation.animation, false),
        enums::MessageContent::MessageVoiceNote(c) => file_identity(&c.voice_note.voice, false),
        enums::MessageContent::MessageAudio(c) => file_identity(&c.audio.audio, false),
        enums::MessageContent::MessageSticker(c) => file_identity(&c.sticker.sticker, false),
        _ => (None, None),
    }
}

/// Map a TDLib File onto (id, size). When prefer_expected is set the expected
/// size wins over the exact size (videos often know only the expected size
/// until the download completes); otherwise the exact size wins (photos).
/// Falls back to the downloaded prefix size when neither is known.
fn file_identity(file: &tt::File, prefer_expected: bool) -> (Option<i64>, Option<i64>) {
    let size = if prefer_expected && file.expected_size > 0 {
        file.expected_size
    } else if file.size > 0 {
        file.size
    } else if file.expected_size > 0 {
        file.expected_size
    } else {
        file.local.downloaded_size
    };
    (Some(file.id as i64), Some(size))
}

fn map_message(
    msg: &tt::Message,
    users: &HashMap<i64, String>,
    titles: &HashMap<i64, String>,
    self_user_id: Option<i64>,
) -> EngineMessage {
    let (file_id, file_size) = media_file_ref(&msg.content);
    let with_file = |media: Media| match file_id {
        Some(id) => media.with_file(id, file_size),
        None => media,
    };
    let (text, media) = match &msg.content {
        enums::MessageContent::MessageText(content) => (content.text.text.clone(), Media::none()),
        enums::MessageContent::MessagePhoto(content) => {
            let label = content
                .photo
                .sizes
                .last()
                .map(|size| format!("Photo {}x{}", size.width, size.height))
                .unwrap_or_else(|| "Photo".to_string());
            (
                content.caption.text.clone(),
                with_file(Media::photo(label)),
            )
        }
        enums::MessageContent::MessageVideo(content) => (
            content.caption.text.clone(),
            with_file(Media::video(
                content.video.file_name.clone(),
                content.video.duration.max(0) as u32,
            )),
        ),
        enums::MessageContent::MessageDocument(content) => (
            content.caption.text.clone(),
            with_file(Media::file(content.document.file_name.clone())),
        ),
        enums::MessageContent::MessageAnimation(content) => (
            content.caption.text.clone(),
            with_file(Media::video(content.animation.file_name.clone(), 0)),
        ),
        enums::MessageContent::MessageVoiceNote(content) => (
            String::new(),
            with_file(Media::voice(
                "Voice message",
                content.voice_note.duration.max(0) as u32,
            )),
        ),
        enums::MessageContent::MessageSticker(_) => (
            String::new(),
            with_file(Media::file("Sticker")),
        ),
        _ => (String::new(), Media::file("Attachment")),
    };
    let author = if msg.is_outgoing {
        self_user_id
            .and_then(|id| users.get(&id).cloned())
            .unwrap_or_else(|| "You".to_string())
    } else {
        match &msg.sender_id {
            enums::MessageSender::User(sender) => users
                .get(&sender.user_id)
                .cloned()
                .unwrap_or_else(|| format!("User {}", sender.user_id)),
            enums::MessageSender::Chat(sender) => titles
                .get(&sender.chat_id)
                .cloned()
                .unwrap_or_else(|| format!("Chat {}", sender.chat_id)),
        }
    };
    let reply_to_id = match &msg.reply_to {
        Some(enums::MessageReplyTo::Message(reply)) => {
            Some(engine_message_id(reply.chat_id, reply.message_id))
        }
        _ => None,
    };
    let reactions = msg
        .interaction_info
        .as_ref()
        .and_then(|info| info.reactions.as_ref())
        .map(|list| {
            list.reactions
                .iter()
                .filter_map(|reaction| match &reaction.r#type {
                    enums::ReactionType::Emoji(emoji) => Some(Reaction {
                        emoji: emoji.emoji.clone(),
                        count: reaction.total_count.max(0) as u32,
                        mine: reaction.is_chosen,
                    }),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    EngineMessage {
        id: engine_message_id(msg.chat_id, msg.id),
        chat_id: msg.chat_id.to_string(),
        author,
        from_me: msg.is_outgoing,
        text,
        at: (msg.date as i64) * 1000,
        reply_to_id,
        edited: msg.edit_date > 0,
        reactions,
        media,
    }
}

impl Engine for TdlibEngine {
    fn engine_info(&self) -> EngineResult<EngineInfo> {
        Ok(EngineInfo {
            kind: "tdlib".to_string(),
            label: "TDLib".to_string(),
            spike: false,
        })
    }

    fn credentials_set(&self, api_id: &str, api_hash: &str) -> EngineResult<CredentialsResponse> {
        let api_id = validate_api_id(api_id)?;
        let api_hash = validate_api_hash(api_hash)?;
        if self.client_id.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
            return Err(EngineError::not_ready("credentials already set"));
        }
        self.secrets
            .set(SECRET_API_ID, &api_id)
            .map_err(EngineError::keychain_unavailable)?;
        if let Err(err) = self.secrets.set(SECRET_API_HASH, &api_hash) {
            let _ = self.secrets.delete(SECRET_API_ID);
            return Err(EngineError::keychain_unavailable(err));
        }
        self.start_client(&api_id, &api_hash)?;
        self.wait_for_auth(|state| *state != AuthState::WaitCredentials);
        // The keychain may have lost its entries while the TDLib database
        // survived: this is the first client start of the launch, so run
        // the same stale pre-login clean as the build path here.
        self.clean_stale_prelogin();
        self.persist()?;
        Ok(CredentialsResponse {
            has_credentials: true,
        })
    }

    fn auth_state_get(&self) -> EngineResult<AuthState> {
        Ok(self.inner.lock().unwrap_or_else(|p| p.into_inner()).auth.clone())
    }

    fn auth_submit(&self, field: &str, value: &str) -> EngineResult<AuthState> {
        let field = field.trim();
        if !matches!(field, "phone" | "code" | "password") {
            return Err(EngineError::invalid_input(
                "field must be phone, code or password",
            ));
        }
        let value = value.trim();
        if value.is_empty() {
            return Err(EngineError::invalid_input("value must not be empty"));
        }
        let client_id = self.ensure_client()?;
        match field {
            "phone" => {
                let phone = validate_phone(value)?;
                let has_qr_link = self
                    .inner
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .qr_link
                    .is_some();
                let client_id = if has_qr_link {
                    self.restart_client()?
                } else {
                    client_id
                };
                {
                    let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                    inner.phone_masked = Some(mask_phone(&phone));
                }
                self.run(functions::set_authentication_phone_number(
                    phone,
                    None,
                    client_id,
                ))?;
                self.wait_for_auth(|state| {
                    *state != AuthState::WaitPhone && *state != AuthState::WaitCredentials
                });
            }
            "code" => {
                self.handle
                    .block_on(functions::check_authentication_code(
                        value.to_string(),
                        client_id,
                    ))
                    .map_err(|err| EngineError::invalid_code(err.message))?;
                self.wait_for_auth(|state| !matches!(state, AuthState::WaitCode { .. }));
            }
            _ => {
                self.handle
                    .block_on(functions::check_authentication_password(
                        value.to_string(),
                        client_id,
                    ))
                    .map_err(|err| EngineError::new("invalid_password", err.message))?;
                self.wait_for_auth(|state| {
                    *state == AuthState::Ready || *state == AuthState::Closed
                });
            }
        }
        self.auth_state_get()
    }

    fn auth_qr_link(&self) -> EngineResult<String> {
        let client_id = match *self.client_id.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(id) => id,
            None => {
                return Err(EngineError::new(
                    "qr_unsupported",
                    "qr login requires api credentials first",
                ))
            }
        };
        // A link cached before this request is stale: only one whose
        // timestamp was advanced by a TDLib update after this point is
        // safe to return early.
        let requested_at = Instant::now();
        {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let (Some(link), Some(at)) = (&inner.qr_link, inner.qr_link_at) {
                if at.elapsed() < QR_LINK_FRESH && at >= requested_at {
                    return Ok(link.clone());
                }
            }
        }
        let restart_for_phone_flow = match self.auth_state_get() {
            Ok(AuthState::WaitCode { .. }) => true,
            // WaitPassword after a QR confirmation must not restart: the
            // handler answers SESSION_PASSWORD_NEEDED and Web K shows the
            // password card against this same client. Only a phone-flow
            // password wait (no QR link ever issued) counts as a switch.
            Ok(AuthState::WaitPassword) => {
                // Guard is dropped before restart_client takes the lock.
                self.inner
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .qr_link
                    .is_none()
            }
            _ => false,
        };
        let client_id = if restart_for_phone_flow {
            self.restart_client()?
        } else {
            client_id
        };
        self.handle
            .block_on(functions::request_qr_code_authentication(vec![], client_id))
            .map_err(|err| EngineError::not_ready(err.message))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut fallback: Option<String> = None;
        loop {
            {
                let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                if let (Some(link), Some(at)) = (&inner.qr_link, inner.qr_link_at) {
                    if at >= requested_at {
                        return Ok(link.clone());
                    }
                    fallback = Some(link.clone());
                }
            }
            if Instant::now() >= deadline {
                return fallback.ok_or_else(|| EngineError::not_ready("qr link not received yet"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn auth_qr_pending(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .qr_link
            .is_some()
    }

    fn accounts_list(&self) -> EngineResult<Vec<AccountSummary>> {
        let needs_refresh = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.auth == AuthState::Ready && inner.self_name.is_none()
        };
        if needs_refresh {
            self.refresh_self();
        }
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.self_user_id.is_none() && inner.self_name.is_none() {
            return Ok(Vec::new());
        }
        let phone_masked = inner
            .self_phone
            .as_deref()
            .map(mask_phone)
            .or_else(|| inner.phone_masked.clone());
        Ok(vec![AccountSummary {
            id: ACCOUNT_ID.to_string(),
            display_name: inner
                .self_name
                .clone()
                .unwrap_or_else(|| "Telegram".to_string()),
            phone_masked,
            unread: inner.dialogs.iter().map(|d| d.unread).sum(),
        }])
    }

    fn accounts_logout(&self) -> EngineResult<LogoutResponse> {
        self.secrets
            .delete(SECRET_API_ID)
            .map_err(EngineError::keychain_unavailable)?;
        self.secrets
            .delete(SECRET_API_HASH)
            .map_err(EngineError::keychain_unavailable)?;
        let _ = self.secrets.delete("tdlib_db_key");
        if let Some(client_id) = self.client_id.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = self.run(functions::log_out(client_id));
            self.wait_for_auth(|state| *state == AuthState::Closed);
            let _ = self.run(functions::close(client_id));
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.auth = AuthState::WaitCredentials;
            inner.qr_link = None;
            inner.qr_link_at = None;
            inner.phone_masked = None;
            inner.has_credentials = false;
            inner.creds = None;
            inner.self_name = None;
            inner.self_phone = None;
            inner.self_user_id = None;
            inner.dialogs.clear();
            inner.messages.clear();
            inner.users.clear();
        }
        let _ = std::fs::remove_dir_all(self.db_dir.join(ACCOUNT_ID));
        let _ = std::fs::remove_dir_all(self.db_dir.join("files"));
        self.persist()?;
        Ok(LogoutResponse { wiped: true })
    }

    fn dialogs_load(&self, folder: &str) -> EngineResult<Vec<DialogSummary>> {
        let folder = folder.trim();
        if !matches!(folder, "all" | "pinned" | "archive" | "unread") {
            return Err(EngineError::invalid_input(
                "folder must be all, pinned, archive or unread",
            ));
        }
        let client_id = self.ensure_ready()?;
        let mut fetched = self.fetch_dialogs(main_chat_list(), client_id)?;
        if matches!(folder, "all" | "archive") {
            fetched.extend(self.fetch_dialogs(archive_chat_list(), client_id)?);
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.dialogs = fetched.clone();
        }
        Ok(fetched
            .into_iter()
            .filter(|d| match folder {
                "pinned" => d.pinned,
                "archive" => d.archived,
                "unread" => d.unread > 0,
                _ => true,
            })
            .collect())
    }

    fn chat_history_load(
        &self,
        chat_id: &str,
        before_id: Option<&str>,
        limit: i64,
    ) -> EngineResult<Vec<EngineMessage>> {
        if limit < 1 || limit > 10_000 {
            return Err(EngineError::invalid_input(
                "limit must be between 1 and 10000",
            ));
        }
        let chat_i64: i64 = chat_id
            .trim()
            .parse()
            .map_err(|_| EngineError::not_found(format!("unknown chat: {chat_id}")))?;
        let client_id = self.ensure_ready()?;
        let want = limit as usize;
        let mut cursor: i64 = before_id
            .and_then(parse_engine_message_id)
            .map(|(_, id)| id)
            .unwrap_or(0);
        let mut collected: Vec<tt::Message> = Vec::new();
        while collected.len() < want {
            let page_want = ((want - collected.len()).min(100)) as i32;
            let response = self.run(functions::get_chat_history(
                chat_i64,
                cursor,
                0,
                page_want,
                false,
                client_id,
            ))?;
            let page: Vec<tt::Message> = match response {
                enums::Messages::Messages(msgs) => {
                    msgs.messages.into_iter().flatten().collect()
                }
                _ => Vec::new(),
            };
            if page.is_empty() {
                break;
            }
            let oldest = page.last().map(|m| m.id).unwrap_or(0);
            for message in page {
                if cursor == 0 || message.id != cursor {
                    collected.push(message);
                }
            }
            if oldest == 0 || oldest == cursor {
                break;
            }
            cursor = oldest;
        }
        collected.truncate(want);
        collected.reverse();
        self.resolve_authors(&collected);
        let (users, titles, self_id) = self.snapshot_names();
        let mapped: Vec<EngineMessage> = collected
            .iter()
            .map(|m| map_message(m, &users, &titles, self_id))
            .collect();
        self.cache_messages(chat_id, mapped.clone());
        Ok(mapped)
    }

    fn message_send(
        &self,
        chat_id: &str,
        text: &str,
        reply_to_id: Option<&str>,
    ) -> EngineResult<EngineMessage> {
        let chat_i64: i64 = chat_id
            .trim()
            .parse()
            .map_err(|_| EngineError::not_found(format!("unknown chat: {chat_id}")))?;
        let client_id = self.ensure_ready()?;
        let reply_to = reply_to_id.and_then(parse_engine_message_id).map(|(_, mid)| {
            enums::InputMessageReplyTo::Message(tt::InputMessageReplyToMessage {
                message_id: mid,
                quote: None,
                checklist_task_id: 0,
            })
        });
        let content = enums::InputMessageContent::InputMessageText(tt::InputMessageText {
            text: tt::FormattedText {
                text: text.to_string(),
                entities: Vec::new(),
            },
            link_preview_options: None,
            clear_draft: false,
        });
        let response = self
            .handle
            .block_on(functions::send_message(
                chat_i64,
                None,
                reply_to,
                None,
                content,
                client_id,
            ))
            .map_err(|err| EngineError::invalid_input(err.message))?;
        let msg = match response {
            enums::Message::Message(m) => m,
            _ => return Err(EngineError::invalid_input("unexpected send response")),
        };
        self.resolve_authors(std::slice::from_ref(&msg));
        let (users, titles, self_id) = self.snapshot_names();
        let mapped = map_message(&msg, &users, &titles, self_id);
        self.cache_messages(chat_id, vec![mapped.clone()]);
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(dialog) = inner.dialogs.iter_mut().find(|d| d.chat_id == chat_id) {
                dialog.last_text = mapped.text.clone();
                dialog.last_at = mapped.at;
                dialog.last_from_me = true;
                dialog.last_read = true;
            }
        }
        Ok(mapped)
    }

    fn message_edit(&self, message_id: &str, text: &str) -> EngineResult<EngineMessage> {
        let (chat_i64, mid) = parse_engine_message_id(message_id)
            .ok_or_else(|| EngineError::not_found("unknown message"))?;
        let client_id = self.ensure_ready()?;
        let content = enums::InputMessageContent::InputMessageText(tt::InputMessageText {
            text: tt::FormattedText {
                text: text.to_string(),
                entities: Vec::new(),
            },
            link_preview_options: None,
            clear_draft: false,
        });
        let response = self
            .handle
            .block_on(functions::edit_message_text(
                chat_i64, mid, content, client_id,
            ))
            .map_err(|err| EngineError::invalid_input(err.message))?;
        let msg = match response {
            enums::Message::Message(m) => m,
            _ => return Err(EngineError::invalid_input("unexpected edit response")),
        };
        self.resolve_authors(std::slice::from_ref(&msg));
        let (users, titles, self_id) = self.snapshot_names();
        let mapped = map_message(&msg, &users, &titles, self_id);
        self.cache_messages(&mapped.chat_id.clone(), vec![mapped.clone()]);
        Ok(mapped)
    }

    fn message_delete(
        &self,
        message_id: &str,
        for_everyone: bool,
    ) -> EngineResult<DeleteOutcome> {
        let (chat_i64, mid) = parse_engine_message_id(message_id)
            .ok_or_else(|| EngineError::not_found("unknown message"))?;
        let client_id = self.ensure_client()?;
        self.run(functions::delete_messages(
            chat_i64,
            vec![mid],
            for_everyone,
            client_id,
        ))?;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(list) = inner.messages.get_mut(&chat_i64.to_string()) {
                list.retain(|m| m.id != message_id);
            }
        }
        Ok(DeleteOutcome {
            deleted_id: message_id.to_string(),
            chat_id: chat_i64.to_string(),
        })
    }

    fn message_forward(
        &self,
        message_id: &str,
        to_chat_id: &str,
    ) -> EngineResult<EngineMessage> {
        let (src_i64, mid) = parse_engine_message_id(message_id)
            .ok_or_else(|| EngineError::not_found("unknown message"))?;
        let dest_i64: i64 = to_chat_id
            .trim()
            .parse()
            .map_err(|_| EngineError::not_found(format!("unknown chat: {to_chat_id}")))?;
        let client_id = self.ensure_ready()?;
        let response = self
            .handle
            .block_on(functions::forward_messages(
                dest_i64,
                None,
                src_i64,
                vec![mid],
                None,
                false,
                false,
                client_id,
            ))
            .map_err(|err| EngineError::invalid_input(err.message))?;
        let first = match response {
            enums::Messages::Messages(msgs) => msgs
                .messages
                .into_iter()
                .flatten()
                .next()
                .ok_or_else(|| EngineError::not_found("unknown message"))?,
            _ => return Err(EngineError::not_found("unknown message")),
        };
        self.resolve_authors(std::slice::from_ref(&first));
        let (users, titles, self_id) = self.snapshot_names();
        let mapped = map_message(&first, &users, &titles, self_id);
        self.cache_messages(&mapped.chat_id.clone(), vec![mapped.clone()]);
        Ok(mapped)
    }

    fn message_toggle_reaction(
        &self,
        message_id: &str,
        emoji: &str,
    ) -> EngineResult<EngineMessage> {
        let (chat_i64, mid) = parse_engine_message_id(message_id)
            .ok_or_else(|| EngineError::not_found("unknown message"))?;
        let client_id = self.ensure_ready()?;
        let currently_mine = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner
                .messages
                .get(&chat_i64.to_string())
                .and_then(|list| list.iter().find(|m| m.id == message_id))
                .map(|m| {
                    m.reactions
                        .iter()
                        .any(|r| r.emoji == emoji && r.mine)
                })
                .unwrap_or(false)
        };
        let reaction_type = enums::ReactionType::Emoji(tt::ReactionTypeEmoji {
            emoji: emoji.to_string(),
        });
        if currently_mine {
            self.run(functions::remove_message_reaction(
                chat_i64,
                mid,
                reaction_type,
                client_id,
            ))?;
        } else {
            self.handle
                .block_on(functions::add_message_reaction(
                    chat_i64,
                    mid,
                    reaction_type,
                    false,
                    false,
                    client_id,
                ))
                .map_err(|err| EngineError::invalid_input(err.message))?;
        }
        let response = self.run(functions::get_message(chat_i64, mid, client_id))?;
        let msg = match response {
            enums::Message::Message(m) => m,
            _ => return Err(EngineError::not_found("unknown message")),
        };
        self.resolve_authors(std::slice::from_ref(&msg));
        let (users, titles, self_id) = self.snapshot_names();
        let mapped = map_message(&msg, &users, &titles, self_id);
        self.cache_messages(&mapped.chat_id.clone(), vec![mapped.clone()]);
        Ok(mapped)
    }

    fn media_download(&self, _message_id: &str) -> EngineResult<DownloadStartResponse> {
        Err(EngineError::not_found(
            "media download arrives with the media milestone",
        ))
    }

    fn file_slice(&self, file_id: i64, offset: i64, limit: i64) -> EngineResult<FileSlice> {
        if file_id <= 0 || offset < 0 || limit <= 0 {
            return Err(EngineError::invalid_input(
                "file_id and limit must be positive; offset must be non-negative",
            ));
        }
        // A client is required (credentials set), but login is not: media may
        // be fetched while the auth state is still being resolved.
        let client_id = self.ensure_client()?;
        let response = self.run(functions::download_file(
            file_id as i32,
            32,
            0,
            0,
            true,
            client_id,
        ))?;
        let file = match response {
            enums::File::File(file) => file,
        };
        // total_size keeps its TDLib meaning. Read bounds use the on-disk
        // metadata capped by that advertised size, so a short local file
        // yields a short part instead of a read_exact error.
        let total_size = if file.expected_size > 0 {
            file.expected_size
        } else {
            file.local.downloaded_size
        };
        use std::io::{Read, Seek, SeekFrom};
        let path = &file.local.path;
        if path.is_empty() {
            return Err(EngineError::not_found("downloaded file has no local path"));
        }
        let mut handle = std::fs::File::open(path)
            .map_err(|err| EngineError::invalid_input(format!("open file: {err}")))?;
        let file_len = handle
            .metadata()
            .map(|m| m.len().min(i64::MAX as u64) as i64)
            .map_err(|err| EngineError::invalid_input(format!("stat file: {err}")))?
            .min(total_size.max(0));
        let (start, end) = slice_bounds(file_len, offset, limit);
        if start >= end {
            return Ok(FileSlice {
                bytes: Vec::new(),
                total_size,
            });
        }
        handle
            .seek(SeekFrom::Start(start as u64))
            .map_err(|err| EngineError::invalid_input(format!("seek file: {err}")))?;
        let want = end - start;
        let mut bytes = Vec::with_capacity(want as usize);
        (&mut handle)
            .take(want as u64)
            .read_to_end(&mut bytes)
            .map_err(|err| EngineError::invalid_input(format!("read file: {err}")))?;
        Ok(FileSlice { bytes, total_size })
    }

    fn media_cancel(&self, _transfer_id: &str) -> EngineResult<OkResponse> {
        Ok(OkResponse { ok: true })
    }

    fn is_transfer_cancelled(&self, _transfer_id: &str) -> bool {
        false
    }

    fn search_messages(
        &self,
        query: &str,
        chat_id: Option<&str>,
    ) -> EngineResult<Vec<SearchResult>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let client_id = self.ensure_ready()?;
        let response = self.run(functions::search_messages(
            None,
            query.to_string(),
            String::new(),
            50,
            None,
            None,
            0,
            0,
            client_id,
        ))?;
        let found = match response {
            enums::FoundMessages::FoundMessages(f) => f.messages,
            _ => Vec::new(),
        };
        self.resolve_authors(&found);
        let (users, titles, self_id) = self.snapshot_names();
        let mut results: Vec<SearchResult> = found
            .iter()
            .map(|m| map_message(m, &users, &titles, self_id))
            .filter(|m| chat_id.map_or(true, |c| c == m.chat_id))
            .map(|m| SearchResult {
                snippet: m.text.chars().take(80).collect(),
                message_id: m.id,
                chat_id: m.chat_id,
            })
            .collect();
        results.truncate(50);
        Ok(results)
    }

    fn settings_get(&self) -> EngineResult<Settings> {
        Ok(self.inner.lock().unwrap_or_else(|p| p.into_inner()).settings.clone())
    }

    fn settings_set(&self, patch: SettingsPatch) -> EngineResult<Settings> {
        let result = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(theme) = &patch.theme {
                if !matches!(theme.as_str(), "system" | "light" | "dark") {
                    return Err(EngineError::invalid_input(
                        "theme must be system, light or dark",
                    ));
                }
                inner.settings.theme = theme.clone();
            }
            if let Some(text_size) = patch.text_size {
                if !(12..=24).contains(&text_size) {
                    return Err(EngineError::invalid_input(
                        "text_size must be between 12 and 24",
                    ));
                }
                inner.settings.text_size = text_size;
            }
            if let Some(enter_to_send) = patch.enter_to_send {
                inner.settings.enter_to_send = enter_to_send;
            }
            if let Some(dir) = &patch.downloads_dir {
                inner.settings.downloads_dir = dir.clone();
            }
            inner.settings.clone()
        };
        self.persist()?;
        Ok(result)
    }

    fn dialog_get(&self, chat_id: &str) -> EngineResult<Option<DialogSummary>> {
        {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(dialog) = inner.dialogs.iter().find(|d| d.chat_id == chat_id) {
                return Ok(Some(dialog.clone()));
            }
        }
        let Ok(client_id) = self.ensure_client() else {
            return Ok(None);
        };
        let Ok(chat_i64) = chat_id.trim().parse::<i64>() else {
            return Ok(None);
        };
        if let Ok(enums::Chat::Chat(chat)) = self.run(functions::get_chat(chat_i64, client_id)) {
            if let Some(last) = &chat.last_message {
                self.resolve_authors(std::slice::from_ref(last));
            }
            let (users, titles, self_id) = self.snapshot_names();
            let dialog = map_dialog(&chat, &users, &titles, self_id);
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            match inner.dialogs.iter_mut().find(|d| d.chat_id == dialog.chat_id) {
                Some(slot) => *slot = dialog.clone(),
                None => inner.dialogs.push(dialog.clone()),
            }
            return Ok(Some(dialog));
        }
        Ok(None)
    }

    fn unread_total(&self) -> EngineResult<u32> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .dialogs
            .iter()
            .map(|d| d.unread)
            .sum())
    }
}

fn is_stale_prelogin(auth: &AuthState, auth_seen: bool, qr_link: Option<&str>) -> bool {
    auth_seen
        && (matches!(auth, AuthState::WaitPassword)
            || (*auth == AuthState::WaitPhone && qr_link.is_some()))
}

fn main_chat_list() -> enums::ChatList {
    enums::ChatList::Main
}

fn archive_chat_list() -> enums::ChatList {
    enums::ChatList::Archive
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector::builders::{engine_message_id_for_tl, tl_message_id_str};

    #[test]
    fn qr_link_token_parses_base64url() {
        assert_eq!(
            parse_qr_link_token("tg://login?token=aGVsbG8"),
            Some(b"hello".to_vec())
        );
        assert_eq!(
            parse_qr_link_token("tg://login?token=-_8"),
            Some(vec![251, 255])
        );
        assert_eq!(
            parse_qr_link_token("tg://login?token=SGVsbG8td29ybGQh"),
            Some(b"Hello-world!".to_vec())
        );
        assert_eq!(parse_qr_link_token("https://example.com"), None);
    }

    #[test]
    fn engine_message_ids_round_trip_through_builders() {
        let id = engine_message_id(-100123456789, 987654321);
        assert_eq!(tl_message_id_str("-100123456789", &id), 987654321);
        assert_eq!(engine_message_id_for_tl("-100123456789", 987654321), id);
        assert_eq!(
            parse_engine_message_id(&id),
            Some((-100123456789, 987654321))
        );
    }

    #[test]
    fn stale_prelogin_predicate_covers_restored_states() {
        assert!(is_stale_prelogin(&AuthState::WaitPassword, true, None));
        assert!(is_stale_prelogin(&AuthState::WaitPhone, true, Some("tg://login?token=x")));
        assert!(!is_stale_prelogin(&AuthState::WaitPassword, false, None));
        assert!(!is_stale_prelogin(&AuthState::WaitPhone, true, None));
        assert!(!is_stale_prelogin(&AuthState::Ready, true, None));
        assert!(!is_stale_prelogin(
            &AuthState::WaitCode {
                phone_masked: String::new(),
                resend_in_sec: 0,
                code_type: String::new(),
                code_length: 0,
            },
            true,
            None
        ));
    }

    #[test]
    fn tdlib_engine_without_credentials_reports_wait_credentials() {
        let engine = TdlibEngine::with_secret_store(
            Arc::new(crate::secrets::InMemorySecretStore::new()),
            None,
            std::env::temp_dir().join("tdlib-engine-test-no-creds"),
        );
        assert_eq!(
            engine.auth_state_get().unwrap(),
            AuthState::WaitCredentials
        );
        let err = engine.auth_qr_link().unwrap_err();
        assert_eq!(err.code, "qr_unsupported");
        assert!(
            !engine.auth_qr_pending(),
            "no QR link was issued, so wait_password is not QR-origin"
        );
    }

    #[test]
    fn should_apply_rejects_stale_epoch_and_client() {
        assert!(should_apply(7, 7, 42, Some(42)), "current update applies");
        assert!(!should_apply(6, 7, 42, Some(42)), "old epoch drops");
        assert!(!should_apply(7, 7, 41, Some(42)), "old client drops");
        assert!(!should_apply(7, 7, 42, None), "no current client drops");
    }

    #[test]
    fn trim_credentials_normalises_both_halves() {
        assert_eq!(
            trim_credentials(" 1234567\n", " 0123456789abcdef0123456789abcdef \t"),
            Some(("1234567".to_string(), "0123456789abcdef0123456789abcdef".to_string()))
        );
        assert_eq!(trim_credentials("  ", "hash"), None);
        assert_eq!(trim_credentials("id", "  "), None);
    }

    #[test]
    fn slice_bounds_clamps_to_file_length() {
        assert_eq!(slice_bounds(100, 10, 5), (10, 15), "normal middle part");
        assert_eq!(slice_bounds(100, 98, 10), (98, 100), "partial tail");
        assert_eq!(slice_bounds(100, 120, 10), (100, 100), "offset past EOF is empty");
        assert_eq!(slice_bounds(0, 0, 16), (0, 0), "empty file is empty");
        // A zero limit is rejected by the caller; the pure helper still
        // returns an empty range rather than panicking.
        assert_eq!(slice_bounds(100, 10, 0), (10, 10));
    }

    #[test]
    fn code_type_wire_maps_generated_variants() {
        use tt::{
            AuthenticationCodeTypeCall, AuthenticationCodeTypeFlashCall,
            AuthenticationCodeTypeFragment, AuthenticationCodeTypeSms,
            AuthenticationCodeTypeTelegramMessage,
        };
        let cases: Vec<(enums::AuthenticationCodeType, &str, u32)> = vec![
            (enums::AuthenticationCodeType::TelegramMessage(AuthenticationCodeTypeTelegramMessage { length: 5 }), "app", 5),
            (enums::AuthenticationCodeType::Sms(AuthenticationCodeTypeSms { length: 6 }), "sms", 6),
            (enums::AuthenticationCodeType::Call(AuthenticationCodeTypeCall { length: 4 }), "call", 4),
            (enums::AuthenticationCodeType::FlashCall(AuthenticationCodeTypeFlashCall { pattern: "x".into() }), "flash_call", 0),
            (enums::AuthenticationCodeType::Fragment(AuthenticationCodeTypeFragment { url: "https://fragment.com".into(), length: 7 }), "fragment_sms", 7),
        ];
        for (kind, wire, length) in cases {
            assert_eq!(code_type_wire(&kind), (wire.to_string(), length));
        }
    }
}


