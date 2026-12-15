use crate::engine::{Engine, MockEngine, SPIKE_CHAT_ID, SPIKE_TITLE};
use crate::secrets::{FailingSecretStore, InMemorySecretStore, SecretStore};
use crate::types::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const VALID_HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn test_engine() -> MockEngine {
    MockEngine::with_secret_store(Arc::new(InMemorySecretStore::new()), None)
}

fn ready_engine() -> MockEngine {
    let engine = test_engine();
    engine
        .credentials_set("123456", VALID_HASH)
        .expect("credentials");
    engine
        .auth_submit("phone", "+1 555 123 4567")
        .expect("phone");
    engine.auth_submit("code", "12345").expect("code");
    engine
        .auth_submit("password", "any-non-empty-password")
        .expect("password");
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);
    engine
}

fn err_code<T: std::fmt::Debug>(result: EngineResult<T>) -> String {
    match result {
        Ok(value) => panic!("expected error, got {value:?}"),
        Err(err) => err.code,
    }
}

fn temp_settings_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "telegram-rust-desktop-test-{}-{tag}-{nanos}.json",
        std::process::id()
    ))
}

#[test]
fn auth_transition_happy_path_and_wrong_code_rejected() {
    let engine = test_engine();
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitCredentials
    );
    // Phone before credentials is not accepted.
    assert_eq!(
        err_code(engine.auth_submit("phone", "+15551234567")),
        "not_ready"
    );

    let response = engine
        .credentials_set("123456", VALID_HASH)
        .expect("credentials");
    assert!(response.has_credentials);
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitPhone
    );

    // Wrong field for the current state.
    assert_eq!(err_code(engine.auth_submit("code", "12345")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("bogus", "x")), "invalid_input");
    assert_eq!(
        err_code(engine.auth_submit("phone", "   ")),
        "invalid_input"
    );

    let state = engine
        .auth_submit("phone", "+1 555 123 4567")
        .expect("phone");
    match &state {
        AuthState::WaitCode {
            phone_masked,
            resend_in_sec,
            code_type,
            code_length,
        } => {
            assert!(phone_masked.ends_with("67"), "masked phone: {phone_masked}");
            assert!(
                !phone_masked.contains("555"),
                "phone leaked: {phone_masked}"
            );
            assert_eq!(*resend_in_sec, 60);
            assert_eq!(code_type, "app");
            assert_eq!(*code_length, 5);
        }
        other => panic!("expected wait_code, got {other:?}"),
    }

    // Wrong code: typed invalid_code, state stays wait_code.
    assert_eq!(
        err_code(engine.auth_submit("code", "99999")),
        "invalid_code"
    );
    assert!(matches!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitCode { .. }
    ));

    let state = engine.auth_submit("code", "12345").expect("code");
    assert_eq!(state, AuthState::WaitPassword);

    assert_eq!(
        err_code(engine.auth_submit("password", "  ")),
        "invalid_input"
    );
    let state = engine
        .auth_submit("password", " correct horse ")
        .expect("password");
    assert_eq!(state, AuthState::Ready);

    assert_eq!(
        err_code(engine.auth_submit("phone", "+15550000000")),
        "not_ready"
    );
}

#[test]
fn credentials_validation_rejects_bad_hash_and_bad_id() {
    let engine = test_engine();
    for (id, hash) in [
        ("12a3", VALID_HASH),
        ("0", VALID_HASH),
        ("0000", VALID_HASH),
        ("", VALID_HASH),
        ("123456", "short"),
        ("123456", "gggggggggggggggggggggggggggggggg"),
        ("123456", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        ("123456", ""),
    ] {
        assert_eq!(
            err_code(engine.credentials_set(id, hash)),
            "invalid_input",
            "id={id} hash={hash}"
        );
        assert_eq!(
            engine.auth_state_get().expect("state"),
            AuthState::WaitCredentials
        );
    }
}

#[test]
fn credentials_keychain_failure_is_typed_and_writes_no_plaintext() {
    let path = temp_settings_path("keychain-fail");
    let engine = MockEngine::with_secret_store(Arc::new(FailingSecretStore), Some(path.clone()));
    let err = engine
        .credentials_set("123456", VALID_HASH)
        .expect_err("must fail");
    assert_eq!(err.code, "keychain_unavailable");
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitCredentials
    );
    if let Ok(content) = std::fs::read_to_string(&path) {
        assert!(
            !content.contains(VALID_HASH),
            "plaintext hash written: {content}"
        );
        assert!(
            !content.contains("123456"),
            "plaintext id written: {content}"
        );
        let _ = std::fs::remove_file(&path);
    }
}

#[test]
fn history_paging_for_spike_10k() {
    let engine = ready_engine();

    let page = engine
        .chat_history_load(SPIKE_CHAT_ID, None, 3)
        .expect("newest page");
    let ids: Vec<&str> = page.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["m-9998", "m-9999", "m-10000"]);
    assert!(
        page.windows(2).all(|w| w[0].at < w[1].at),
        "timestamps ascending"
    );
    assert!(page.iter().all(|m| m.chat_id == SPIKE_CHAT_ID));

    // beforeId is exclusive: the page ends just before m-9998.
    let page = engine
        .chat_history_load(SPIKE_CHAT_ID, Some("m-9998"), 3)
        .expect("beforeId page");
    let ids: Vec<&str> = page.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["m-9995", "m-9996", "m-9997"]);

    // Near the start the page is short rather than wrapping.
    let page = engine
        .chat_history_load(SPIKE_CHAT_ID, Some("m-4"), 10)
        .expect("start page");
    let ids: Vec<&str> = page.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["m-1", "m-2", "m-3"]);

    let first = engine
        .chat_history_load(SPIKE_CHAT_ID, Some("m-2"), 5)
        .expect("first page");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, "m-1");

    assert_eq!(
        err_code(engine.chat_history_load("c-nope", None, 5)),
        "not_found"
    );
    assert_eq!(
        err_code(engine.chat_history_load(SPIKE_CHAT_ID, Some("m-99999"), 5)),
        "not_found"
    );
    assert_eq!(
        err_code(engine.chat_history_load(SPIKE_CHAT_ID, None, 0)),
        "invalid_input"
    );
    assert_eq!(
        err_code(engine.chat_history_load(SPIKE_CHAT_ID, Some("  "), 5)),
        "invalid_input"
    );
}

#[test]
fn send_edit_delete_forward_overlay() {
    let engine = ready_engine();

    let sent = engine
        .message_send("c-alice", "  hello spike  ", None)
        .expect("send");
    assert_eq!(sent.text, "hello spike");
    assert!(sent.from_me);
    assert!(sent.id.starts_with("m-local-"));

    let history = engine
        .chat_history_load("c-alice", None, 100)
        .expect("history");
    assert_eq!(history.len(), 61);
    assert_eq!(history.last().expect("last").id, sent.id);
    // Regression: sending must not rewrite the generated final row.
    let generated_last = &history[history.len() - 2];
    assert_eq!(generated_last.id, "c-alice-m-60");
    assert_eq!(
        generated_last.text,
        "Sent the mockups — take a look when you are free."
    );
    assert!(generated_last.at < sent.at);

    let edited = engine
        .message_edit(&sent.id, "edited text")
        .expect("edit sent");
    assert_eq!(edited.text, "edited text");
    assert!(edited.edited);
    let history = engine
        .chat_history_load("c-alice", None, 100)
        .expect("history");
    assert_eq!(history.last().expect("last").text, "edited text");

    // Editing a generated row layers an override over it.
    let edited_generated = engine
        .message_edit("m-2", "edited generated")
        .expect("edit generated");
    assert!(edited_generated.edited);
    let page = engine
        .chat_history_load(SPIKE_CHAT_ID, Some("m-4"), 3)
        .expect("page");
    let row = page.iter().find(|m| m.id == "m-2").expect("m-2 row");
    assert_eq!(row.text, "edited generated");
    assert!(row.edited);

    let forwarded = engine.message_forward(&sent.id, "c-bob").expect("forward");
    assert_eq!(forwarded.chat_id, "c-bob");
    assert_eq!(forwarded.text, "edited text");
    assert_ne!(forwarded.id, sent.id);
    let bob_history = engine
        .chat_history_load("c-bob", None, 100)
        .expect("bob history");
    assert_eq!(bob_history.last().expect("last").id, forwarded.id);

    let deleted = engine.message_delete(&sent.id, true).expect("delete");
    assert_eq!(deleted.deleted_id, sent.id);
    assert_eq!(deleted.chat_id, "c-alice");
    let history = engine
        .chat_history_load("c-alice", None, 100)
        .expect("history");
    assert_eq!(history.len(), 60);
    assert!(history.iter().all(|m| m.id != sent.id));
    assert_eq!(
        err_code(engine.message_edit(&sent.id, "again")),
        "not_found"
    );

    assert_eq!(
        err_code(engine.message_send("c-alice", "   ", None)),
        "invalid_input"
    );
    assert_eq!(
        err_code(engine.message_send("c-alice", &"x".repeat(4097), None)),
        "invalid_input"
    );
    assert_eq!(
        err_code(engine.message_send("c-nope", "hi", None)),
        "not_found"
    );
    assert_eq!(
        err_code(engine.message_forward("m-99999", "c-bob")),
        "not_found"
    );
    assert_eq!(
        err_code(engine.message_forward("m-1", "c-nope")),
        "not_found"
    );
}

#[test]
fn reply_to_validation() {
    let engine = ready_engine();
    let sent = engine
        .message_send(SPIKE_CHAT_ID, "reply target check", Some("m-9999"))
        .expect("reply send");
    assert_eq!(sent.reply_to_id.as_deref(), Some("m-9999"));
    assert_eq!(
        err_code(engine.message_send("c-alice", "cross chat", Some("m-9999"))),
        "invalid_input"
    );
    assert_eq!(
        err_code(engine.message_send("c-alice", "bad reply", Some("m-99999"))),
        "not_found"
    );
}

#[test]
fn reaction_toggle() {
    let engine = ready_engine();
    // m-37 carries a generated thumbs-up with count 2, not mine.
    let toggled = engine
        .message_toggle_reaction("m-37", "👍")
        .expect("toggle on");
    let reaction = toggled
        .reactions
        .iter()
        .find(|r| r.emoji == "👍")
        .expect("thumbs up");
    assert!(reaction.mine);
    assert_eq!(reaction.count, 3);

    let toggled = engine
        .message_toggle_reaction("m-37", "👍")
        .expect("toggle off");
    let reaction = toggled
        .reactions
        .iter()
        .find(|r| r.emoji == "👍")
        .expect("thumbs up");
    assert!(!reaction.mine);
    assert_eq!(reaction.count, 2);

    // A fresh emoji is added, then removed when toggled back to zero.
    let toggled = engine
        .message_toggle_reaction("m-1", "🔥")
        .expect("new reaction");
    assert!(
        toggled
            .reactions
            .iter()
            .any(|r| r.emoji == "🔥" && r.count == 1 && r.mine)
    );
    let toggled = engine
        .message_toggle_reaction("m-1", "🔥")
        .expect("remove reaction");
    assert!(toggled.reactions.iter().all(|r| r.emoji != "🔥"));

    assert_eq!(
        err_code(engine.message_toggle_reaction("m-1", "  ")),
        "invalid_input"
    );
    assert_eq!(
        err_code(engine.message_toggle_reaction("m-99999", "👍")),
        "not_found"
    );

    // The toggle is layered in the overlay, visible in history.
    let page = engine
        .chat_history_load(SPIKE_CHAT_ID, Some("m-38"), 1)
        .expect("page");
    assert_eq!(page[0].id, "m-37");
    assert!(
        page[0]
            .reactions
            .iter()
            .any(|r| r.emoji == "👍" && r.count == 2)
    );
}

#[test]
fn settings_persist_round_trip_in_temp_dir() {
    let path = temp_settings_path("settings");
    let defaults = Settings::default();
    {
        let engine =
            MockEngine::with_secret_store(Arc::new(InMemorySecretStore::new()), Some(path.clone()));
        assert_eq!(engine.settings_get().expect("get"), defaults);
        engine
            .credentials_set("123456", VALID_HASH)
            .expect("credentials");
        let updated = engine
            .settings_set(SettingsPatch {
                theme: Some("dark".to_string()),
                text_size: Some(18),
                enter_to_send: Some(false),
                downloads_dir: Some("/tmp/spike-downloads".to_string()),
            })
            .expect("set");
        assert_eq!(updated.theme, "dark");
        assert_eq!(updated.text_size, 18);
        assert!(!updated.enter_to_send);
        assert_eq!(updated.downloads_dir, "/tmp/spike-downloads");

        // A patch with one bad field applies nothing.
        assert_eq!(
            err_code(engine.settings_set(SettingsPatch {
                theme: Some("light".to_string()),
                text_size: Some(11),
                enter_to_send: None,
                downloads_dir: None,
            })),
            "invalid_input"
        );
        assert_eq!(
            err_code(engine.settings_set(SettingsPatch {
                theme: Some("neon".to_string()),
                text_size: None,
                enter_to_send: None,
                downloads_dir: None,
            })),
            "invalid_input"
        );
        assert_eq!(engine.settings_get().expect("get").theme, "dark");
    }
    {
        let engine =
            MockEngine::with_secret_store(Arc::new(InMemorySecretStore::new()), Some(path.clone()));
        let loaded = engine.settings_get().expect("get after reload");
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.text_size, 18);
        assert!(!loaded.enter_to_send);
        assert_eq!(loaded.downloads_dir, "/tmp/spike-downloads");

        let content = std::fs::read_to_string(&path).expect("settings file");
        assert!(!content.contains(VALID_HASH), "secret in settings file");
        assert!(!content.contains("apiHash"), "apiHash key in settings file");
        assert!(content.contains("hasCredentials"));
        assert!(content.contains("authKind"));
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn dialogs_folder_filter() {
    let engine = ready_engine();
    let all = engine.dialogs_load("all").expect("all");
    assert_eq!(all.len(), 12);
    assert!(
        all.iter()
            .any(|d| d.chat_id == SPIKE_CHAT_ID && d.title == SPIKE_TITLE)
    );
    assert!(all.iter().any(|d| d.kind == "channel"));
    assert!(all.iter().any(|d| d.kind == "group"));
    assert!(all.iter().any(|d| d.muted));

    let pinned = engine.dialogs_load("pinned").expect("pinned");
    assert_eq!(pinned.len(), 3);
    assert!(pinned.iter().all(|d| d.pinned));

    let archive = engine.dialogs_load("archive").expect("archive");
    assert_eq!(archive.len(), 2);
    assert!(archive.iter().all(|d| d.archived));

    let unread = engine.dialogs_load("unread").expect("unread");
    assert!(!unread.is_empty());
    assert!(unread.iter().all(|d| d.unread > 0));

    assert_eq!(err_code(engine.dialogs_load("bogus")), "invalid_input");

    // Other chats carry 60 generated messages.
    let alice = engine
        .chat_history_load("c-alice", None, 100)
        .expect("alice history");
    assert_eq!(alice.len(), 60);
    assert_eq!(alice.first().expect("first").id, "c-alice-m-1");
}

#[test]
fn logout_resets_to_wait_credentials() {
    let store = Arc::new(InMemorySecretStore::new());
    let engine = MockEngine::with_secret_store(store.clone(), None);
    engine
        .credentials_set("123456", VALID_HASH)
        .expect("credentials");
    engine.auth_submit("phone", "+15551234567").expect("phone");
    engine.auth_submit("code", "12345").expect("code");
    engine.auth_submit("password", "pw").expect("password");
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);
    let sent = engine
        .message_send("c-alice", "before logout", None)
        .expect("send");

    let wiped = engine.accounts_logout().expect("logout");
    assert!(wiped.wiped);
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitCredentials
    );
    assert_eq!(store.get(crate::secrets::SECRET_API_ID).expect("get"), None);
    assert_eq!(
        store.get(crate::secrets::SECRET_API_HASH).expect("get"),
        None
    );
    let accounts = engine.accounts_list().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, "acct-1");
    assert_eq!(accounts[0].phone_masked, None);

    // Overlay is wiped: the sent message is gone from history.
    let history = engine
        .chat_history_load("c-alice", None, 100)
        .expect("history");
    assert_eq!(history.len(), 60);
    assert!(history.iter().all(|m| m.id != sent.id));

    // A fresh login can start again.
    engine
        .credentials_set("123456", VALID_HASH)
        .expect("credentials again");
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::WaitPhone
    );
}

#[test]
fn media_download_and_cancel() {
    let engine = ready_engine();
    // m-25 is a generated photo in the spike chat.
    let start = engine.media_download("m-25").expect("download");
    assert!(start.transfer_id.starts_with("transfer-"));
    assert!(!engine.is_transfer_cancelled(&start.transfer_id));

    let cancelled = engine.media_cancel(&start.transfer_id).expect("cancel");
    assert!(cancelled.ok);
    assert!(engine.is_transfer_cancelled(&start.transfer_id));

    assert_eq!(err_code(engine.media_cancel("transfer-99999")), "not_found");
    assert_eq!(err_code(engine.media_download("m-99999")), "not_found");
    // m-1 is a text-only generated message.
    assert_eq!(err_code(engine.media_download("m-1")), "invalid_input");
}

#[test]
fn search_messages_finds_generated_and_sent() {
    let engine = ready_engine();
    let results = engine
        .search_messages("SPIKE ARCHIVE MESSAGE 10000", Some(SPIKE_CHAT_ID))
        .expect("search spike");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].message_id, "m-10000");
    assert!(results[0].snippet.contains("10000"));

    engine
        .message_send("c-alice", "zebra-hello spike", None)
        .expect("send");
    let results = engine
        .search_messages("zebra-hello", Some("c-alice"))
        .expect("search alice");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].chat_id, "c-alice");

    assert_eq!(
        err_code(engine.search_messages("x", Some("c-nope"))),
        "not_found"
    );
    assert_eq!(
        err_code(engine.search_messages("   ", None)),
        "invalid_input"
    );
}

#[test]
fn contract_serialization_shapes() {
    let info = EngineInfo {
        kind: "mock".to_string(),
        label: "Spike demo".to_string(),
        spike: true,
    };
    let value = serde_json::to_value(&info).expect("engine_info json");
    assert_eq!(value["kind"], "mock");
    assert_eq!(value["spike"], true);

    let auth = AuthState::WaitCode {
        phone_masked: "+•••67".to_string(),
        resend_in_sec: 60,
        code_type: "app".to_string(),
        code_length: 5,
    };
    let value = serde_json::to_value(&auth).expect("auth json");
    assert_eq!(value["kind"], "wait_code");
    assert_eq!(value["phoneMasked"], "+•••67");
    assert_eq!(value["resendInSec"], 60);
    assert_eq!(value["codeType"], "app");
    assert_eq!(value["codeLength"], 5);

    let settings = Settings::default();
    let value = serde_json::to_value(&settings).expect("settings json");
    assert_eq!(value["theme"], "system");
    assert_eq!(value["textSize"], 16);
    assert_eq!(value["enterToSend"], true);
    assert_eq!(value["downloadsDir"], "");

    let err = EngineError::invalid_code("nope");
    let value = serde_json::to_value(&err).expect("error json");
    assert_eq!(value["code"], "invalid_code");
    assert_eq!(value["message"], "nope");

    let event = EngineEvent {
        seq: 7,
        account_id: "acct-1".to_string(),
        kind: "message_upsert".to_string(),
        data: serde_json::Value::Null,
    };
    let value = serde_json::to_value(&event).expect("event json");
    assert_eq!(value["seq"], 7);
    assert_eq!(value["accountId"], "acct-1");
    assert_eq!(value["kind"], "message_upsert");
}
#[test]
fn auth_parity_wrong_state_resend_and_five_attempt_lockout() {
    let engine = test_engine();
    // From wait_credentials every auth_submit field is not_ready.
    assert_eq!(err_code(engine.auth_submit("phone", "+15551234567")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("code", "12345")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("password", "pw")), "not_ready");

    engine.credentials_set("123456", VALID_HASH).expect("credentials");
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::WaitPhone);
    // credentials_set is only valid from wait_credentials.
    assert_eq!(err_code(engine.credentials_set("123456", VALID_HASH)), "not_ready");
    // In wait_phone only field=phone is accepted.
    assert_eq!(err_code(engine.auth_submit("code", "12345")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("password", "pw")), "not_ready");

    let state = engine.auth_submit("phone", "+1 555 123 4567").expect("phone");
    let masked = match &state {
        AuthState::WaitCode { phone_masked, resend_in_sec, .. } => {
            assert_eq!(*resend_in_sec, 60);
            phone_masked.clone()
        }
        other => panic!("expected wait_code, got {other:?}"),
    };
    // credentials_set / password are not_ready in wait_code (and must not
    // count as code attempts).
    assert_eq!(err_code(engine.credentials_set("123456", VALID_HASH)), "not_ready");
    assert_eq!(err_code(engine.auth_submit("password", "pw")), "not_ready");

    // Resend: field=phone in wait_code stays, preserves mask, resets timer;
    // the masked value itself is accepted (ignored beyond non-empty).
    let resent = engine.auth_submit("phone", &masked).expect("resend");
    assert_eq!(resent, AuthState::WaitCode { phone_masked: masked.clone(), resend_in_sec: 60, code_type: "app".to_string(), code_length: 5 });

    // Four wrong codes stay in wait_code; the fifth locks back to wait_phone.
    for _ in 0..4 {
        assert_eq!(err_code(engine.auth_submit("code", "99999")), "invalid_code");
        assert!(matches!(engine.auth_state_get().expect("state"), AuthState::WaitCode { .. }));
    }
    assert_eq!(err_code(engine.auth_submit("code", "99999")), "invalid_code");
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::WaitPhone);
    assert_eq!(engine.accounts_list().expect("accounts")[0].phone_masked, None);

    // Fresh phone -> code cycle works; correct code resets and advances.
    engine.auth_submit("phone", "+1 555 123 4567").expect("phone again");
    assert_eq!(err_code(engine.auth_submit("code", "00000")), "invalid_code");
    let state = engine.auth_submit("code", "12345").expect("correct code");
    assert_eq!(state, AuthState::WaitPassword);
    // In wait_password only field=password is accepted (no resend here).
    assert_eq!(err_code(engine.auth_submit("phone", "+15551234567")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("code", "12345")), "not_ready");
    let state = engine.auth_submit("password", "pw").expect("password");
    assert_eq!(state, AuthState::Ready);
    // Nothing is accepted once ready.
    assert_eq!(err_code(engine.auth_submit("phone", "+15551234567")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("code", "12345")), "not_ready");
    assert_eq!(err_code(engine.auth_submit("password", "pw")), "not_ready");
    assert_eq!(err_code(engine.credentials_set("123456", VALID_HASH)), "not_ready");
}

struct DeleteFailingStore {
    inner: InMemorySecretStore,
}

impl SecretStore for DeleteFailingStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.inner.set(key, value)
    }
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        self.inner.get(key)
    }
    fn delete(&self, _key: &str) -> Result<(), String> {
        Err("simulated keychain delete failure".to_string())
    }
}

#[test]
fn logout_keychain_delete_failure_propagates_and_preserves_state() {
    let store = Arc::new(DeleteFailingStore { inner: InMemorySecretStore::new() });
    let engine = MockEngine::with_secret_store(store.clone(), None);
    engine.credentials_set("123456", VALID_HASH).expect("credentials");
    engine.auth_submit("phone", "+15551234567").expect("phone");
    engine.auth_submit("code", "12345").expect("code");
    engine.auth_submit("password", "pw").expect("password");
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);

    assert_eq!(err_code(engine.accounts_logout()), "keychain_unavailable");
    // Local state is NOT cleared when the keychain delete fails.
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);
    assert!(store.get(crate::secrets::SECRET_API_ID).expect("get").is_some());
}

#[test]
fn persisted_ready_without_keychain_secret_resets_to_wait_credentials() {
    let path = temp_settings_path("persisted-ready-missing-secret");
    let write_ready = |theme: &str, text_size: u32| {
        let persisted = PersistedState {
            settings: Settings {
                theme: theme.to_string(),
                text_size,
                enter_to_send: true,
                downloads_dir: String::new(),
            },
            auth_kind: "ready".to_string(),
            has_credentials: true,
        };
        std::fs::write(&path, serde_json::to_string(&persisted).expect("json")).expect("write");
    };

    // Persisted ready + invalid settings, but the secret store is empty:
    // never trust the file alone; sanitize settings and persist cleaned auth.
    write_ready("neon", 99);
    let engine = MockEngine::with_secret_store(Arc::new(InMemorySecretStore::new()), Some(path.clone()));
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::WaitCredentials);
    let loaded = engine.settings_get().expect("settings");
    assert_eq!(loaded.theme, "system");
    assert_eq!(loaded.text_size, 20);
    let content = std::fs::read_to_string(&path).expect("persisted cleaned state");
    assert!(content.contains("\"hasCredentials\": false"), "cleaned state persisted: {content}");

    // With a seeded secret the persisted ready state is honoured.
    write_ready("dark", 18);
    let store = Arc::new(InMemorySecretStore::new());
    store.set(crate::secrets::SECRET_API_ID, "123456").expect("seed secret");
    let engine = MockEngine::with_secret_store(store, Some(path.clone()));
    assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);
    assert_eq!(engine.settings_get().expect("settings").theme, "dark");

    let _ = std::fs::remove_file(&path);
}
