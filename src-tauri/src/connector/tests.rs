//! Connector tests: fixture-driven dispatch shapes (connector/fixtures)
//! plus focused unit tests. Fixture schema:
//! {method, setup, request, expect_tag, expect_keys,
//!  expect_error_code?, expect_error_type?, expect_array_len?}
//! setup is one of none | wait_phone | wait_code | wait_password | ready
//! and drives a fresh MockEngine to that auth state before dispatch.
//! expect_tag is the TL "_" tag of the result (null for the signIn error
//! fixture); for users.getUsers (a bare array) it is the "_" of element 0.
//! expect_error_code/type, when present, assert dispatch returns that
//! RpcError and its serialized shape contains expect_keys.

use super::builders::*;
use super::handlers::reset_dedup_for_tests;
use super::{RpcError, dispatch, map_engine_error, registered_methods, reset_seq_for_tests};
use crate::engine::{Engine, MockEngine, SPIKE_CHAT_ID};
use crate::secrets::InMemorySecretStore;
use crate::types::{AuthState, EngineError};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const VALID_HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TEST_PHONE: &str = "+1 555 123 4567";

fn test_engine() -> MockEngine {
    MockEngine::with_secret_store(Arc::new(InMemorySecretStore::new()), None)
}

fn engine_for_setup(setup: &str) -> MockEngine {
    let engine = test_engine();
    match setup {
        "none" => engine,
        "wait_phone" => {
            engine
                .credentials_set("123456", VALID_HASH)
                .expect("credentials");
            engine
        }
        "wait_code" => {
            let engine = engine_for_setup("wait_phone");
            engine.auth_submit("phone", TEST_PHONE).expect("phone");
            engine
        }
        "wait_password" => {
            let engine = engine_for_setup("wait_code");
            engine.auth_submit("code", "12345").expect("code");
            engine
        }
        "ready" => {
            let engine = engine_for_setup("wait_password");
            engine
                .auth_submit("password", "any-non-empty-password")
                .expect("password");
            assert_eq!(engine.auth_state_get().expect("state"), AuthState::Ready);
            engine
        }
        other => panic!("unknown fixture setup {other}"),
    }
}

/// Serializes tests that consume the connector sequence counter, so the
/// exact seq assertions in send_message_envelope_shape_and_seq are not
/// raced by the fixture loop (which also sends and reads history).
fn send_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Poison-tolerant lock: a panicking counter test must not cascade
/// PoisonError failures into every later lock-taking test.
fn lock_send() -> std::sync::MutexGuard<'static, ()> {
    match send_lock().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[derive(Debug, Deserialize)]
struct Fixture {
    method: String,
    setup: String,
    request: Value,
    expect_tag: Option<String>,
    expect_keys: Vec<String>,
    expect_error_code: Option<u32>,
    expect_error_type: Option<String>,
    expect_array_len: Option<usize>,
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../connector/fixtures")
}

fn load_fixture(method: &str) -> Fixture {
    let path = fixture_dir().join(format!("{method}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read fixture {}: {err}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("parse {}: {err}", path.display()))
}

#[test]
fn export_login_token_never_fabricates_a_token_for_mock_engine() {
    let _guard = lock_send();
    let engine = engine_for_setup("wait_phone");
    let err = dispatch(&engine, "auth.exportLoginToken", json!({"except_ids": []}))
        .expect_err("mock engine must not fabricate a QR login token");
    assert_eq!(err.code, 400);
    assert_eq!(err.error_type(), "QR_LOGIN_UNSUPPORTED");
}

#[test]
fn export_login_token_tells_webk_to_ask_for_cloud_password() {
    let _guard = lock_send();
    let engine = engine_for_setup("wait_password");
    let err = dispatch(&engine, "auth.exportLoginToken", json!({"except_ids": []}))
        .expect_err("wait_password must surface SESSION_PASSWORD_NEEDED, not a token");
    assert_eq!(err.code, 401);
    assert_eq!(err.error_type(), "SESSION_PASSWORD_NEEDED");
}

#[test]
fn send_code_shape_uses_engine_code_type_and_length() {
    let engine = engine_for_setup("wait_phone");
    let value = dispatch(
        &engine,
        "auth.sendCode",
        json!({"phone_number": TEST_PHONE}),
    )
    .expect("sendCode");
    assert_eq!(value["_"], "auth.sentCode");
    assert_eq!(value["type"]["_"], "auth.sentCodeTypeApp");
    assert_eq!(value["type"]["length"], 5);
    assert_eq!(value["timeout"], 60);
    assert_eq!(value["phone_number"], TEST_PHONE);
}

#[test]
fn fixtures_cover_registry_and_dispatch_shapes() {
    let _guard = lock_send();
    let methods = registered_methods();
    assert_eq!(
        methods.len(),
        26,
        "registry size (batch 1: 8, C4: +3, C4-open: +9, forge fix: +4, QR mock: +1, media slice: +1)"
    );
    // No missing or stray fixture files.
    let mut stems: HashSet<String> = HashSet::new();
    for entry in std::fs::read_dir(fixture_dir()).expect("fixture dir") {
        let entry = entry.expect("fixture entry");
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_suffix(".json") {
            stems.insert(stem.to_string());
        }
    }
    let wanted: HashSet<String> = methods.iter().map(|m| m.to_string()).collect();
    assert_eq!(stems, wanted, "fixture files must match the registry");

    for method in &methods {
        let fixture = load_fixture(method);
        assert_eq!(fixture.method, *method, "fixture method field for {method}");
        let engine = engine_for_setup(&fixture.setup);
        let result = dispatch(&engine, method, fixture.request.clone());
        if let Some(expected_code) = fixture.expect_error_code {
            let err = result.unwrap_err();
            assert_eq!(err.code, expected_code, "{method} error code");
            if let Some(expected_type) = &fixture.expect_error_type {
                assert_eq!(
                    err.error_type(),
                    expected_type.as_str(),
                    "{method} error type"
                );
            }
            let serialized = serde_json::to_value(&err).expect("serialize error");
            for key in &fixture.expect_keys {
                assert!(
                    serialized.get(key).is_some(),
                    "{method} error shape missing key {key}: {serialized}"
                );
            }
            continue;
        }
        let value = result.unwrap_or_else(|err| panic!("{method} dispatch failed: {err}"));
        let target: &Value = match &value {
            Value::Array(items) => {
                if let Some(len) = fixture.expect_array_len {
                    assert_eq!(items.len(), len, "{method} array length");
                }
                assert!(!items.is_empty(), "{method} array must not be empty");
                &items[0]
            }
            other => other,
        };
        if let Some(expected_tag) = &fixture.expect_tag {
            assert_eq!(
                target.get("_").and_then(Value::as_str),
                Some(expected_tag.as_str()),
                "{method} TL tag"
            );
        }
        for key in &fixture.expect_keys {
            assert!(
                target.get(key).is_some(),
                "{method} result missing key {key}: {target}"
            );
        }
    }
}

#[test]
fn unknown_method_is_400_method_not_implemented() {
    let engine = engine_for_setup("ready");
    let err = dispatch(&engine, "messages.getDialogsXYZ", json!({}))
        .expect_err("unknown method must fail");
    assert_eq!(err.code, 400);
    assert_eq!(err.error_type(), "METHOD_NOT_IMPLEMENTED");
    assert!(!matches!(err.code, 303 | 401 | 420 | 500));
    let serialized = serde_json::to_value(&err).expect("serialize");
    assert_eq!(serialized["error_code"], 400);
    assert_eq!(serialized["code"], 400);
    assert_eq!(serialized["type"], "METHOD_NOT_IMPLEMENTED");
    assert!(
        serialized["error_message"]
            .as_str()
            .expect("error_message string")
            .starts_with("METHOD_NOT_IMPLEMENTED")
    );
}

#[test]
fn peer_id_determinism_and_namespaces() {
    assert_eq!(user_id_for_chat("c-alice"), user_id_for_chat("c-alice"));
    assert_ne!(user_id_for_chat("c-alice"), user_id_for_chat("c-bob"));
    assert_ne!(
        user_id_for_chat("c-news"),
        channel_id_for_chat("c-news"),
        "user and channel namespaces must differ for the same string"
    );
    assert_ne!(user_id_for_chat("c-team"), basic_chat_id_for_chat("c-team"));
    assert_ne!(self_user_id(), user_id_for_chat("c-alice"));
    for id in [
        user_id_for_chat("c-alice"),
        channel_id_for_chat("c-news"),
        basic_chat_id_for_chat("c-team"),
        self_user_id(),
    ] {
        assert!(
            (1_000_000_007..=2_000_000_006).contains(&id),
            "minted id in documented range: {id}"
        );
    }
    // Reverse resolution round-trips through the engine dialogs.
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let resolved = resolve_peer(&engine, &input_peer_for_dialog(&alice)).expect("resolve alice");
    assert_eq!(resolved.chat_id, "c-alice");
    let news = engine
        .dialog_get("c-news")
        .expect("get")
        .expect("news dialog");
    let resolved = resolve_peer(&engine, &input_peer_for_dialog(&news)).expect("resolve news");
    assert_eq!(resolved.chat_id, "c-news");
}

#[test]
fn send_message_envelope_shape_and_seq() {
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let peer = input_peer_for_dialog(&alice);
    let first = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer.clone(), "message": "hello envelope", "random_id": 777001}),
    )
    .expect("send first");
    assert_eq!(first["_"], "updates");
    assert_eq!(first["seq"], 1, "connector seq counter starts at 1");
    assert_eq!(first["updates"].as_array().expect("updates").len(), 2);
    // Pairing combo: updateMessageID FIRST (onUpdateMessageId sets
    // pendingByMessageId), then the new-message update carrying pts.
    assert_eq!(first["updates"][0]["_"], "updateMessageID");
    assert_eq!(first["updates"][0]["random_id"], 777001);
    assert_eq!(first["updates"][1]["_"], "updateNewMessage");
    assert_eq!(first["updates"][1]["pts"], 1, "pts counter starts at 1");
    assert_eq!(first["updates"][1]["pts_count"], 1);
    let tl_message = &first["updates"][1]["message"];
    assert_eq!(
        first["updates"][0]["id"], tl_message["id"],
        "updateMessageID id is the served message id"
    );
    assert_eq!(tl_message["message"], "hello envelope");
    assert_eq!(tl_message["pFlags"]["out"], true);
    assert_eq!(tl_message["random_id"], 777001);
    assert!(tl_message["id"].as_i64().expect("message id") > 0);
    assert_eq!(first["users"][0]["pFlags"]["self"], true);
    assert_eq!(first["chats"], json!([]), "user chat has no chat object");

    let second = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer.clone(), "message": "second envelope", "random_id": 777002}),
    )
    .expect("send second");
    assert_eq!(second["seq"], 2);
    assert_eq!(second["updates"][1]["pts"], 2);

    // Dedup: same (chat, random_id) replays the stored envelope.
    let replay = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer, "message": "hello envelope", "random_id": 777001}),
    )
    .expect("replay");
    assert_eq!(replay, first, "duplicate random_id replays stored envelope");
}

#[test]
fn get_password_parseable_shape() {
    // Forge spec: ONE parseable shape for every engine incl. mock
    // (layer.d.ts:5513 AccountPassword): has_password true, SHA256-PBKDF2
    // ModPow algos with salt1/salt2 byte arrays, srp_id 0, hint "".
    // srp_B is 256-byte BE(2) (srp.ts:62 requires 248..=256; a [0]
    // placeholder would throw in computeSRP before checkPassword).
    let engine = engine_for_setup("wait_password");
    let value = dispatch(&engine, "account.getPassword", json!({})).expect("getPassword");
    assert_eq!(value["_"], "account.password");
    assert_eq!(value["pFlags"]["has_password"], true);
    let algo = &value["current_algo"];
    assert_eq!(
        algo["_"],
        "passwordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow"
    );
    assert_eq!(algo["salt1"].as_array().expect("salt1").len(), 32);
    assert_eq!(algo["salt2"].as_array().expect("salt2").len(), 32);
    assert_eq!(algo["g"], 3);
    assert_eq!(algo["p"].as_array().expect("p").len(), 256);
    let srp_b = value["srp_B"].as_array().expect("srp_B");
    assert_eq!(srp_b.len(), 256);
    assert_eq!(srp_b[255], Value::from(2));
    assert_eq!(value["srp_id"], 0);
    assert_eq!(value["hint"], "");
    assert_eq!(value["new_algo"], *algo, "new_algo is the same kdf algo");
    assert_eq!(
        value["new_secure_algo"]["_"],
        "securePasswordKdfAlgoPBKDF2HMACSHA512iter100000"
    );
    assert_eq!(
        value["new_secure_algo"]["salt"]
            .as_array()
            .expect("secure salt")
            .len(),
        32
    );
    assert_eq!(
        value["secure_random"].as_array().expect("secure_random").len(),
        32
    );
}

#[test]
fn password_algo_real_path_params_pass_srp_shape_checks() {
    // account_get_password keeps the full SRP parameter set: known DH
    // prime (256 bytes), g=3, 32-byte salts -- the checks webk srp.ts
    // computeSRP performs on shape. Exercised directly on the builder.
    let algo = crate::connector::handlers::password_algo();
    assert_eq!(
        algo["_"],
        "passwordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow"
    );
    assert_eq!(algo["g"], 3);
    assert_eq!(algo["p"].as_array().expect("p bytes").len(), 256);
    assert_eq!(algo["salt1"].as_array().expect("salt1").len(), 32);
    assert_eq!(algo["salt2"].as_array().expect("salt2").len(), 32);
}

#[test]
fn sign_in_wrong_code_then_mock_authorization() {
    let engine = engine_for_setup("wait_code");
    assert_eq!(engine.engine_info().expect("info").kind, "mock");
    let wrong = dispatch(
        &engine,
        "auth.signIn",
        json!({"phone_number": TEST_PHONE, "phone_code_hash": "x", "phone_code": "99999"}),
    )
    .expect_err("wrong code must fail");
    assert_eq!(wrong.code, 400);
    assert_eq!(wrong.error_type(), "PHONE_CODE_INVALID");

    // Forge spec: correct code on the MOCK engine returns
    // auth.authorization directly (no 401 SESSION_PASSWORD_NEEDED).
    let right = dispatch(
        &engine,
        "auth.signIn",
        json!({"phone_number": TEST_PHONE, "phone_code_hash": "x", "phone_code": "12345"}),
    )
    .expect("correct mock code returns authorization directly");
    assert_eq!(right["_"], "auth.authorization");
    assert_eq!(right["user"]["pFlags"]["self"], true);
}

#[test]
fn get_history_pages_in_tl_descending_order() {
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let peer = input_peer_for_dialog(&alice);
    let first = dispatch(
        &engine,
        "messages.getHistory",
        json!({"peer": peer.clone(), "offset_id": 0, "limit": 2}),
    )
    .expect("first page");
    // More remain below a 2-message page of 60: slice with total count.
    assert_eq!(first["_"], "messages.messagesSlice");
    assert_eq!(first["count"], 60);
    assert_eq!(first["topics"], json!([]));
    let first_ids: Vec<i64> = first["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["id"].as_i64().expect("id"))
        .collect();
    assert_eq!(first_ids, vec![60, 59]);
    let second = dispatch(
        &engine,
        "messages.getHistory",
        json!({"peer": peer.clone(), "offset_id": 59, "limit": 2}),
    )
    .expect("second page");
    let second_ids: Vec<i64> = second["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["id"].as_i64().expect("id"))
        .collect();
    assert_eq!(second_ids, vec![58, 57]);
    assert_eq!(second["_"], "messages.messagesSlice");
    assert_eq!(second["count"], 58, "matching below offset 59");
    // add_offset skips newest-first entries of the matching set.
    let skipped = dispatch(
        &engine,
        "messages.getHistory",
        json!({"peer": peer.clone(), "offset_id": 0, "add_offset": 1, "limit": 2}),
    )
    .expect("add_offset page");
    let skipped_ids: Vec<i64> = skipped["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["id"].as_i64().expect("id"))
        .collect();
    assert_eq!(skipped_ids, vec![59, 58], "add_offset=1 skips id 60");
    assert_eq!(skipped["count"], 60);
    // Final page (nothing below): plain messages.messages, no count.
    let tail = dispatch(
        &engine,
        "messages.getHistory",
        json!({"peer": peer.clone(), "offset_id": 3, "limit": 10}),
    )
    .expect("tail page");
    assert_eq!(tail["_"], "messages.messages");
    let tail_ids: Vec<i64> = tail["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["id"].as_i64().expect("id"))
        .collect();
    assert_eq!(tail_ids, vec![2, 1]);
    // Spike chat sanity: newest generated id is 10000 without storing it.
    let spike = engine
        .dialog_get(SPIKE_CHAT_ID)
        .expect("get")
        .expect("spike dialog");
    let spike_page = dispatch(
        &engine,
        "messages.getHistory",
        json!({"peer": input_peer_for_dialog(&spike), "offset_id": 0, "limit": 1}),
    )
    .expect("spike page");
    assert_eq!(spike_page["messages"][0]["id"], 10000);
}

#[test]
fn rpc_error_serializes_both_shapes() {
    let err: RpcError = RpcError::new(400, "METHOD_NOT_IMPLEMENTED blah");
    let value = serde_json::to_value(&err).expect("serialize");
    assert_eq!(value["error_code"], 400);
    assert_eq!(value["error_message"], "METHOD_NOT_IMPLEMENTED blah");
    assert_eq!(value["code"], 400);
    assert_eq!(value["type"], "METHOD_NOT_IMPLEMENTED");
    assert_eq!(value["message"], "METHOD_NOT_IMPLEMENTED blah");
}

#[test]
fn updates_get_state_shape_and_pts_tracks_connector_seq() {
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let expected_unread: u64 = engine
        .dialogs_load("all")
        .expect("dialogs")
        .iter()
        .map(|dialog| u64::from(dialog.unread))
        .sum();
    let initial = dispatch(&engine, "updates.getState", json!({})).expect("getState");
    assert_eq!(initial["_"], "updates.state");
    assert_eq!(
        initial["pts"], 0,
        "pts is the current connector seq (none consumed yet)"
    );
    assert_eq!(initial["seq"], 0);
    assert_eq!(initial["qts"], 0);
    assert!(initial["date"].as_i64().expect("date") > 0);
    assert_eq!(initial["unread_count"], expected_unread);

    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let sent = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": input_peer_for_dialog(&alice), "message": "seq tracker", "random_id": 777101}),
    )
    .expect("send");
    assert_eq!(sent["seq"], 1);
    let after = dispatch(&engine, "updates.getState", json!({})).expect("getState after send");
    assert_eq!(
        after["pts"], 1,
        "getState pts tracks the connector seq after a send"
    );
    assert_eq!(after["seq"], 1);
}

#[test]
fn contacts_get_contacts_empty_shape() {
    let engine = engine_for_setup("ready");
    let value =
        dispatch(&engine, "contacts.getContacts", json!({"hash": "0"})).expect("getContacts");
    assert_eq!(value["_"], "contacts.contacts");
    assert_eq!(value["contacts"], json!([]));
    assert_eq!(value["users"], json!([]));
    assert_eq!(value["saved_count"], 0);
}

#[test]
fn account_get_content_settings_shape() {
    let engine = engine_for_setup("ready");
    let value =
        dispatch(&engine, "account.getContentSettings", json!({})).expect("getContentSettings");
    assert_eq!(value["_"], "account.contentSettings");
    assert_eq!(
        value["pFlags"],
        json!({}),
        "pFlags present, both sensitive flags off"
    );
    assert!(value["pFlags"].get("sensitive_enabled").is_none());
    assert!(value["pFlags"].get("sensitive_can_change").is_none());
}

#[test]
fn notify_settings_shape_matches_peer_notify_settings_tl() {
    // webk/src/layer.d.ts:2371 peerNotifySettings: show_previews / silent /
    // mute_until are the fields Web K reads; builders.rs:224 is pinned here.
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let unmuted = notify_settings_for_dialog(&alice);
    assert_eq!(unmuted["_"], "peerNotifySettings");
    assert_eq!(unmuted["show_previews"], true);
    assert_eq!(unmuted["silent"], false);
    assert_eq!(
        unmuted["mute_until"],
        if alice.muted { 2147483647 } else { 0 }
    );
    let mut muted = alice.clone();
    muted.muted = true;
    let muted_settings = notify_settings_for_dialog(&muted);
    assert_eq!(muted_settings["mute_until"], 2147483647);
}

#[test]
fn help_get_config_shape() {
    // webk/src/layer.d.ts:4463 Config.config required fields.
    let engine = engine_for_setup("ready");
    let value = dispatch(&engine, "help.getConfig", json!({})).expect("getConfig");
    assert_eq!(value["_"], "config");
    assert_eq!(value["pFlags"], json!({}));
    assert_eq!(value["test_mode"], false);
    assert_eq!(value["this_dc"], 2);
    assert_eq!(value["webfile_dc_id"], 2);
    assert_eq!(value["message_length_max"], 4096);
    assert_eq!(value["caption_length_max"], 1024);
    assert!(value["dc_options"].as_array().expect("dc_options").len() == 1);
    assert_eq!(value["dc_options"][0]["_"], "dcOption");
    assert!(value["date"].as_i64().expect("date") > 0);
    assert!(value["expires"].as_i64().expect("expires") > value["date"].as_i64().expect("date"));
    assert_eq!(value["reactions_default"]["_"], "reactionEmoji");
    for key in [
        "dc_txt_domain_name", "chat_size_max", "megagroup_size_max",
        "forwarded_count_max", "edit_time_limit", "revoke_time_limit",
        "revoke_pm_time_limit", "me_url_prefix", "suggested_lang_code",
    ] {
        assert!(value.get(key).is_some(), "config missing key {key}");
    }
}

#[test]
fn help_get_app_config_shape() {
    // Traced dialog-open blocker: input.finishPeerChange awaits
    // apiManagerProxy.getAppConfig() in its Promise.all.
    let engine = engine_for_setup("ready");
    let value =
        dispatch(&engine, "help.getAppConfig", json!({"hash": 0})).expect("getAppConfig");
    assert_eq!(value["_"], "help.appConfig");
    assert_eq!(value["hash"], 1);
    assert_eq!(value["config"]["hash"], 1);
    assert_eq!(value["config"]["premium_purchase_blocked"], false);
    for key in [
        "chatlists_joined_limit_default",
        "chatlists_joined_limit_premium",
        "chatlist_invites_limit_default",
        "chatlist_invites_limit_premium",
        "chatlist_update_period",
    ] {
        assert!(
            value["config"].get(key).is_some(),
            "appConfig missing required key {key}"
        );
    }
}

#[test]
fn reactions_shapes() {
    let engine = engine_for_setup("ready");
    let available = dispatch(&engine, "messages.getAvailableReactions", json!({"hash": 0}))
        .expect("getAvailableReactions");
    assert_eq!(available["_"], "messages.availableReactions");
    assert_eq!(available["hash"], 1);
    assert_eq!(available["reactions"], json!([]));

    for method in ["messages.getTopReactions", "messages.getRecentReactions"] {
        let value = dispatch(&engine, method, json!({"limit": 3, "hash": 0}))
            .unwrap_or_else(|err| panic!("{method}: {err}"));
        assert_eq!(value["_"], "messages.reactions", "{method} tag");
        assert_eq!(value["hash"], 1, "{method} hash");
        let reactions = value["reactions"].as_array().expect("reactions");
        assert_eq!(reactions.len(), 3, "{method} respects limit");
        assert_eq!(reactions[0]["_"], "reactionEmoji");
        assert!(reactions[0]["emoticon"].as_str().expect("emoticon").len() > 0);
    }
}

#[test]
fn get_full_user_shapes() {
    let engine = engine_for_setup("ready");
    let alice = dispatch(
        &engine,
        "users.getFullUser",
        json!({"id": {"_": "inputUser", "user_id": user_id_for_chat("c-alice"), "access_hash": 0}}),
    )
    .expect("getFullUser alice");
    assert_eq!(alice["_"], "users.userFull");
    assert_eq!(alice["full_user"]["_"], "userFull");
    assert_eq!(alice["full_user"]["id"], user_id_for_chat("c-alice"));
    assert_eq!(alice["full_user"]["settings"]["_"], "peerSettings");
    assert_eq!(
        alice["full_user"]["notify_settings"]["_"],
        "peerNotifySettings"
    );
    assert_eq!(alice["full_user"]["common_chats_count"], 0);
    assert_eq!(alice["users"][0]["_"], "user");
    assert_eq!(alice["chats"], json!([]));

    let self_full = dispatch(
        &engine,
        "users.getFullUser",
        json!({"id": {"_": "inputUserSelf"}}),
    )
    .expect("getFullUser self");
    assert_eq!(self_full["full_user"]["id"], self_user_id());
    assert_eq!(self_full["users"][0]["pFlags"]["self"], true);

    let unknown = dispatch(
        &engine,
        "users.getFullUser",
        json!({"id": {"_": "inputUser", "user_id": 4242424242i64, "access_hash": 0}}),
    )
    .expect_err("unknown user must fail");
    assert_eq!(unknown.error_type(), "USER_ID_INVALID");
}

#[test]
fn get_full_channel_and_full_chat_shapes() {
    let engine = engine_for_setup("ready");
    let news = dispatch(
        &engine,
        "channels.getFullChannel",
        json!({"channel": {"_": "inputChannel", "channel_id": channel_id_for_chat("c-news"), "access_hash": minted_access_hash("channel", "c-news")}}),
    )
    .expect("getFullChannel news");
    assert_eq!(news["_"], "messages.chatFull");
    let full = &news["full_chat"];
    assert_eq!(full["_"], "channelFull");
    assert_eq!(full["id"], channel_id_for_chat("c-news"));
    assert_eq!(full["chat_photo"]["_"], "photoEmpty");
    assert_eq!(full["notify_settings"]["_"], "peerNotifySettings");
    assert!(full["bot_info"].as_array().expect("bot_info").is_empty());
    assert!(full.get("pts").is_some());
    assert_eq!(news["chats"][0]["_"], "channel");

    let team = dispatch(
        &engine,
        "messages.getFullChat",
        json!({"chat_id": basic_chat_id_for_chat("c-team")}),
    )
    .expect("getFullChat team");
    assert_eq!(team["_"], "messages.chatFull");
    let full = &team["full_chat"];
    assert_eq!(full["_"], "chatFull");
    assert_eq!(full["id"], basic_chat_id_for_chat("c-team"));
    assert_eq!(full["participants"]["_"], "chatParticipantsForbidden");
    assert_eq!(
        full["participants"]["self_participant"]["_"],
        "chatParticipant"
    );
    assert_eq!(team["chats"][0]["_"], "chat");

    // Wrong-kind peers are honest errors, not fabricated full objects:
    // a user dialog resolved where a channel was asked for.
    let wrong = dispatch(
        &engine,
        "channels.getFullChannel",
        json!({"channel": {"_": "inputPeerUser", "user_id": user_id_for_chat("c-alice"), "access_hash": minted_access_hash("user", "c-alice")}}),
    )
    .expect_err("user dialog is not a channel");
    assert_eq!(wrong.error_type(), "CHANNEL_INVALID");
}

#[test]
fn get_peer_settings_shape() {
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let value = dispatch(
        &engine,
        "messages.getPeerSettings",
        json!({"peer": input_peer_for_dialog(&alice)}),
    )
    .expect("getPeerSettings");
    assert_eq!(value["_"], "messages.peerSettings");
    assert_eq!(value["settings"], json!({"_": "peerSettings", "pFlags": {}}));
    assert_eq!(value["users"][0]["_"], "user");
    assert_eq!(value["chats"], json!([]));
}

#[test]
fn pts_and_seq_are_separate_counters() {
    // Forge spec: sendMessage bumps pts AND seq; readHistory bumps pts
    // ONLY; getState reports the two counters independently.
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let peer = input_peer_for_dialog(&alice);
    let sent = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer.clone(), "message": "counter one", "random_id": 881001}),
    )
    .expect("send one");
    assert_eq!(sent["seq"], 1);
    assert_eq!(sent["updates"][1]["pts"], 1);

    let read = dispatch(
        &engine,
        "messages.readHistory",
        json!({"peer": peer.clone(), "max_id": 60}),
    )
    .expect("readHistory");
    assert_eq!(read["_"], "messages.affectedMessages");
    assert_eq!(read["pts"], 2, "readHistory bumps pts only");
    assert_eq!(read["pts_count"], 1);
    assert_eq!(read["offset"], 0);

    let state = dispatch(&engine, "updates.getState", json!({})).expect("getState");
    assert_eq!(state["pts"], 2);
    assert_eq!(state["seq"], 1, "seq untouched by readHistory");

    let sent2 = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer, "message": "counter two", "random_id": 881002}),
    )
    .expect("send two");
    assert_eq!(sent2["seq"], 2);
    assert_eq!(sent2["updates"][1]["pts"], 3);
}

#[test]
fn get_difference_empty_state_and_pts_bump() {
    // Empty updates.difference; state pts = max(req, current) with the
    // counter bumped to req when ahead; .state AND .intermediate_state
    // both present (apiUpdatesManager:480 reads .state for _=difference).
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let empty = dispatch(
        &engine,
        "updates.getDifference",
        json!({"pts": 0, "date": 0, "qts": -1}),
    )
    .expect("getDifference 0");
    assert_eq!(empty["_"], "updates.difference");
    assert_eq!(empty["new_messages"], json!([]));
    assert_eq!(empty["new_update_ids"], json!([]));
    assert_eq!(empty["deleted_update_ids"], json!([]));
    assert_eq!(empty["other_updates"], json!([]));
    assert_eq!(empty["chats"], json!([]));
    assert_eq!(empty["users"], json!([]));
    assert_eq!(empty["state"], empty["intermediate_state"]);
    assert_eq!(empty["state"]["_"], "updates.state");
    assert_eq!(empty["state"]["pts"], 0);
    assert_eq!(empty["state"]["seq"], 0);
    assert_eq!(empty["state"]["qts"], 0);
    assert_eq!(empty["state"]["unread_count"], 0);
    assert!(empty["state"]["date"].as_i64().expect("date") > 0);

    let ahead = dispatch(
        &engine,
        "updates.getDifference",
        json!({"pts": 41, "date": 0, "qts": -1}),
    )
    .expect("getDifference 41");
    assert_eq!(ahead["state"]["pts"], 41, "counter bumped to req");

    let behind = dispatch(
        &engine,
        "updates.getDifference",
        json!({"pts": 5, "date": 0, "qts": -1}),
    )
    .expect("getDifference 5");
    assert_eq!(behind["state"]["pts"], 41, "pts never moves backwards");
    assert_eq!(behind["state"]["seq"], 0, "getDifference does not bump seq");

    let state = dispatch(&engine, "updates.getState", json!({})).expect("getState");
    assert_eq!(state["pts"], 41, "getState sees the bumped pts counter");
}

#[test]
fn get_channel_difference_empty_final_both_names() {
    // Empty channelDifference per layer.d.ts:6245, final=true so
    // apiUpdatesManager does not recurse; pts echoes the request.
    let engine = engine_for_setup("ready");
    for method in ["updates.getChannelDifference", "channels.getDifference"] {
        let value = dispatch(
            &engine,
            method,
            json!({"channel": {"_": "inputChannel", "channel_id": channel_id_for_chat("c-news"), "access_hash": minted_access_hash("channel", "c-news")}, "filter": {"_": "channelMessagesFilterEmpty"}, "pts": 7, "limit": 1000}),
        )
        .unwrap_or_else(|err| panic!("{method}: {err}"));
        assert_eq!(value["_"], "updates.channelDifference", "{method}");
        assert_eq!(value["pFlags"]["final"], true, "{method}");
        assert_eq!(value["pts"], 7, "{method}");
        assert_eq!(value["new_messages"], json!([]));
        assert_eq!(value["other_updates"], json!([]));
        assert_eq!(value["chats"], json!([]));
        assert_eq!(value["users"], json!([]));
    }
}

#[test]
fn check_password_drives_engine_and_is_idempotent() {
    // Accept any proof: wait_password submits to the engine -> Ready;
    // a repeat call on Ready returns authorization without submitting.
    let engine = engine_for_setup("wait_password");
    let proof = json!({"password": {"_": "inputCheckPasswordSRP", "srp_id": 0, "A": [2], "M1": [3]}});
    let first = dispatch(&engine, "auth.checkPassword", proof.clone()).expect("checkPassword");
    assert_eq!(first["_"], "auth.authorization");
    assert_eq!(first["user"]["pFlags"]["self"], true);
    assert_eq!(
        engine.auth_state_get().expect("state"),
        AuthState::Ready,
        "engine driven wait_password -> ready"
    );
    let second = dispatch(&engine, "auth.checkPassword", proof).expect("checkPassword again");
    assert_eq!(second["_"], "auth.authorization", "idempotent on ready");

    let err = dispatch(&engine_for_setup("wait_code"), "auth.checkPassword", json!({"password": {}}))
        .expect_err("checkPassword before password step must fail");
    assert_eq!(err.code, 400);
    assert_eq!(err.error_type(), "AUTH_NOT_READY");
}

#[test]
fn resolve_peer_strict() {
    // STRICT (forge spec): object only, tags inputPeerUser/inputPeerChat/
    // inputPeerChannel/inputUserSelf (+inputPeerSelf), integral ids,
    // minted access_hash for user/channel. Everything else is 400.
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let good = input_peer_for_dialog(&alice);
    assert_eq!(
        resolve_peer(&engine, &good).expect("good peer").chat_id,
        "c-alice"
    );
    let cases: Vec<Value> = vec![
        json!(user_id_for_chat("c-alice")), // bare number
        json!("c-alice"),                   // bare engine chat string
        json!(peer_object_for_dialog(&alice)), // output peer tag
        json!({"_": "inputPeerEmpty"}),
        json!({"_": "inputUser", "user_id": user_id_for_chat("c-alice"), "access_hash": minted_access_hash("user", "c-alice")}),
        json!({"_": "inputPeerUser", "user_id": user_id_for_chat("c-alice")}), // no access_hash
        json!({"_": "inputPeerUser", "user_id": user_id_for_chat("c-alice"), "access_hash": minted_access_hash("user", "c-alice") + 1}),
        json!({"_": "inputPeerUser", "user_id": 1.5, "access_hash": minted_access_hash("user", "c-alice")}),
        json!({"_": "inputPeerUser", "user_id": "1160034779", "access_hash": minted_access_hash("user", "c-alice")}),
        json!({"_": "inputPeerChat", "chat_id": user_id_for_chat("c-alice")}), // user id as chat
        json!({"_": "inputPeerChannel", "channel_id": channel_id_for_chat("c-news"), "access_hash": 0}),
    ];
    for case in cases {
        let err = resolve_peer(&engine, &case).expect_err("strict peer must reject");
        assert_eq!(err.code, 400, "case {case}");
        assert_eq!(err.error_type(), "PEER_ID_INVALID", "case {case}");
    }
    // Self tags resolve to the synthetic self dialog (minted self id).
    for tag in ["inputUserSelf", "inputPeerSelf"] {
        let resolved = resolve_peer(&engine, &json!({"_": tag})).expect("self resolves");
        assert_eq!(resolved.chat_id, "self");
        assert_eq!(user_id_for_chat(&resolved.chat_id), self_user_id());
    }
}

#[test]
fn get_users_cap_and_integral_ids() {
    let engine = engine_for_setup("ready");
    let too_many: Vec<Value> = (0..101).map(|_| json!({"_": "inputUserSelf"})).collect();
    let err = dispatch(&engine, "users.getUsers", json!({"id": too_many}))
        .expect_err("101 ids must fail");
    assert_eq!(err.code, 400);
    let exactly: Vec<Value> = (0..100).map(|_| json!({"_": "inputUserSelf"})).collect();
    let ok = dispatch(&engine, "users.getUsers", json!({"id": exactly})).expect("100 ids ok");
    assert_eq!(ok.as_array().expect("array").len(), 100);
    for bad_id in [
        json!({"_": "inputUser", "user_id": 1.5, "access_hash": 0}),
        json!({"_": "inputUser", "user_id": "123", "access_hash": 0}),
        json!(2.5),
    ] {
        let err = dispatch(&engine, "users.getUsers", json!({"id": [bad_id.clone()]}))
            .expect_err("non-integral id must fail");
        assert_eq!(err.code, 400, "bad id {bad_id}");
        assert_eq!(err.error_type(), "USER_ID_INVALID", "bad id {bad_id}");
    }
}

#[test]
fn parse_i64_integral_only() {
    assert_eq!(parse_i64_value(&json!(5)), Some(5));
    assert_eq!(parse_i64_value(&json!(-5)), Some(-5));
    assert_eq!(parse_i64_value(&json!(i64::MAX)), Some(i64::MAX));
    assert_eq!(parse_i64_value(&json!(u64::MAX)), None, "overflow rejected");
    assert_eq!(parse_i64_value(&json!(5.0)), None, "floats rejected");
    assert_eq!(parse_i64_value(&json!(5.5)), None);
    assert_eq!(parse_i64_value(&json!("5")), None, "strings rejected");
    assert_eq!(parse_i64_value(&Value::Null), None);
    assert_eq!(parse_i64_value(&Value::Bool(true)), None);
}

#[test]
fn rpc_error_truncation_and_keychain_generic() {
    let err = RpcError::new(400, "x".repeat(200));
    assert_eq!(err.message.chars().count(), 64, "error echoes truncated to 64");
    let mapped = map_engine_error(
        EngineError::keychain_unavailable(
            "secret path /home/node/.config/secret-store.db must not echo",
        ),
        None,
    );
    assert_eq!(mapped.error_type(), "KEYCHAIN_UNAVAILABLE");
    assert!(
        mapped.message.contains("keychain unavailable"),
        "fixed generic message: {}",
        mapped.message
    );
    assert!(!mapped.message.contains("secret"), "no engine detail echoed");
    assert!(mapped.message.chars().count() <= 64);
}

#[test]
fn send_message_random_id_validation() {
    // Integral i64 required; floats/strings(non-numeric)/missing are
    // 400. A decimal string (Web K randomLong() form) is accepted and
    // echoed verbatim, and dedups against its numeric form.
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let peer = input_peer_for_dialog(&alice);
    for bad in [json!(1.5), json!("abc"), json!(true), json!([1])] {
        let err = dispatch(
            &engine,
            "messages.sendMessage",
            json!({"peer": peer.clone(), "message": "x", "random_id": bad.clone()}),
        )
        .expect_err("bad random_id must fail");
        assert_eq!(err.code, 400, "random_id {bad}");
        assert_eq!(err.error_type(), "RANDOM_ID_INVALID", "random_id {bad}");
    }
    let missing = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer.clone(), "message": "x"}),
    )
    .expect_err("missing random_id must fail");
    assert_eq!(missing.error_type(), "RANDOM_ID_INVALID");

    let sent = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer.clone(), "message": "string random", "random_id": "881777001"}),
    )
    .expect("decimal-string random_id accepted (randomLong form)");
    assert_eq!(sent["updates"][0]["random_id"], "881777001");
    assert_eq!(sent["updates"][1]["message"]["random_id"], "881777001");
    let replay = dispatch(
        &engine,
        "messages.sendMessage",
        json!({"peer": peer, "message": "string random", "random_id": 881777001}),
    )
    .expect("numeric replay dedups by i64 value");
    assert_eq!(replay, sent);
}

#[test]
fn send_dedup_bounded_fifo_1024() {
    // 1025 distinct sends evict the first entry (FIFO cap 1024); the
    // last entry still replays verbatim.
    let _guard = lock_send();
    reset_seq_for_tests();
    reset_dedup_for_tests();
    let engine = engine_for_setup("ready");
    let alice = engine
        .dialog_get("c-alice")
        .expect("get")
        .expect("alice dialog");
    let peer = input_peer_for_dialog(&alice);
    let send = |random_id: i64| {
        dispatch(
            &engine,
            "messages.sendMessage",
            json!({"peer": peer.clone(), "message": "dedup flood", "random_id": random_id}),
        )
        .expect("send")
    };
    let first = send(990_000_001);
    let mut last = first.clone();
    for i in 2..=1025_i64 {
        last = send(990_000_000 + i);
    }
    let replay_first = send(990_000_001);
    assert_ne!(replay_first, first, "oldest entry evicted at cap 1024");
    let replay_last = send(990_000_000 + 1025);
    assert_eq!(replay_last, last, "newest entry still replayed verbatim");
}

#[test]
fn get_dialogs_limit_offset_slice() {
    // limit/offset_id honored: truncated page is dialogsSlice{count}.
    let engine = engine_for_setup("ready");
    let total: i64 = engine
        .dialogs_load("all")
        .expect("dialogs")
        .iter()
        .filter(|d| !d.archived)
        .count() as i64;
    let empty_peer = json!({"_": "inputPeerEmpty"});
    let page1 = dispatch(
        &engine,
        "messages.getDialogs",
        json!({"folder_id": 0, "offset_date": 0, "offset_id": 0, "offset_peer": empty_peer.clone(), "limit": 2, "hash": 0}),
    )
    .expect("dialogs page1");
    assert_eq!(page1["_"], "messages.dialogsSlice");
    assert_eq!(page1["count"], total);
    assert_eq!(page1["dialogs"].as_array().expect("dialogs").len(), 2);
    let cursor = page1["dialogs"][1]["top_message"]
        .as_i64()
        .expect("cursor top_message");
    // Real Web K sends the cursor dialog's own peer as offset_peer
    // (top_message ids collide across mock dialogs, so the peer is
    // what disambiguates the anchor).
    let cursor_peer_out = page1["dialogs"][1]["peer"].clone();
    let cursor_dialog = engine
        .dialogs_load("all")
        .expect("dialogs")
        .into_iter()
        .find(|d| peer_object_for_dialog(d) == cursor_peer_out)
        .expect("cursor dialog");
    let page2 = dispatch(
        &engine,
        "messages.getDialogs",
        json!({"folder_id": 0, "offset_date": 0, "offset_id": cursor, "offset_peer": input_peer_for_dialog(&cursor_dialog), "limit": 2, "hash": 0}),
    )
    .expect("dialogs page2");
    assert_eq!(page2["_"], "messages.dialogsSlice");
    assert_eq!(page2["dialogs"].as_array().expect("dialogs").len(), 2);
    assert_ne!(
        page2["dialogs"][0]["peer"], cursor_peer_out,
        "page2 starts after the cursor dialog"
    );
    let all = dispatch(
        &engine,
        "messages.getDialogs",
        json!({"folder_id": 0, "offset_date": 0, "offset_id": 0, "offset_peer": {"_": "inputPeerEmpty"}, "limit": 500, "hash": 0}),
    )
    .expect("dialogs all");
    assert_eq!(all["_"], "messages.dialogs", "untruncated page is plain dialogs");
    assert_eq!(all["dialogs"].as_array().expect("dialogs").len() as i64, total);
}

/// Minimal RFC 4648 decoder for asserting the {__b64} wire field in tests.
fn decode_b64(text: &str) -> Vec<u8> {
    fn digit(byte: u8) -> u8 {
        match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 0,
            other => panic!("bad base64 byte {other}"),
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let n = ((digit(bytes[i]) as u32) << 18)
            | ((digit(bytes[i + 1]) as u32) << 12)
            | ((digit(bytes[i + 2]) as u32) << 6)
            | digit(bytes[i + 3]) as u32;
        out.push((n >> 16) as u8);
        if bytes[i + 2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if bytes[i + 3] != b'=' {
            out.push(n as u8);
        }
        i += 4;
    }
    out
}

#[test]
fn mock_file_slice_is_deterministic_and_clamps() {
    let engine = test_engine();
    let first = engine.file_slice(77, 0, 8).expect("direct slice");
    let second = engine.file_slice(77, 0, 8).expect("repeat slice");
    assert_eq!(first.total_size, 1024 * 1024, "virtual file is 1 MiB");
    assert_eq!(first.bytes.len(), 8);
    assert_eq!(first.bytes, second.bytes, "same absolute position is stable");

    let part = dispatch(
        &engine,
        "upload.getFile",
        json!({
            "location": {"volume_id": 77, "local_id": 0, "secret": 0},
            "offset": 10,
            "limit": 5,
        }),
    )
    .expect("part dispatch");
    assert_eq!(part["_"], "upload.file");
    assert_eq!(part["type"]["_"], "storage.fileUnknown");
    let expected = engine.file_slice(77, 10, 5).expect("expected part");
    assert_eq!(decode_b64(part["bytes"]["__b64"].as_str().expect("b64")), expected.bytes);

    // Offset beyond the end is an empty part, not an error.
    let past = dispatch(
        &engine,
        "upload.getFile",
        json!({
            "location": {"id": "77"},
            "offset": 1024 * 1024 + 10,
            "limit": 5,
        }),
    )
    .expect("past-end dispatch");
    assert_eq!(decode_b64(past["bytes"]["__b64"].as_str().expect("b64")), Vec::<u8>::new());

    // A zero limit is clamped to one byte (Web K always sends >0).
    let zero = dispatch(
        &engine,
        "upload.getFile",
        json!({"location": {"volume_id": 77}, "offset": 0, "limit": 0}),
    )
    .expect("zero-limit dispatch");
    assert_eq!(decode_b64(zero["bytes"]["__b64"].as_str().expect("b64")).len(), 1);

    // Negative offset is rejected with a TL-shaped error.
    let err = dispatch(
        &engine,
        "upload.getFile",
        json!({"location": {"volume_id": 77}, "offset": -1, "limit": 5}),
    )
    .expect_err("negative offset");
    assert_eq!(err.error_type(), "INVALID_PARAMS");
}

#[test]
fn media_file_ref_extracts_file_identity_from_content() {
    use tdlib_rs::{enums, types as tt};

    let file = |id: i32, size: i64| tt::File {
        id,
        size,
        ..Default::default()
    };

    let photo = tt::MessagePhoto {
        photo: tt::Photo {
            sizes: vec![
                tt::PhotoSize {
                    photo: file(11, 100),
                    width: 10,
                    height: 10,
                    ..Default::default()
                },
                tt::PhotoSize {
                    photo: file(12, 900),
                    width: 90,
                    height: 90,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        crate::tdlib_engine::media_file_ref(&enums::MessageContent::MessagePhoto(photo)),
        (Some(12), Some(900)),
        "largest photo size wins"
    );

    let video = tt::MessageVideo {
        video: tt::Video {
            duration: 1,
            width: 2,
            height: 3,
            file_name: String::new(),
            mime_type: String::new(),
            has_stickers: false,
            supports_streaming: false,
            minithumbnail: None,
            thumbnail: None,
            video: tt::File {
                id: 22,
                size: 50,
                expected_size: 500,
                ..Default::default()
            },
        },
        alternative_videos: Vec::new(),
        storyboards: Vec::new(),
        cover: None,
        start_timestamp: 0,
        caption: Default::default(),
        show_caption_above_media: false,
        has_spoiler: false,
        is_secret: false,
    };
    assert_eq!(
        crate::tdlib_engine::media_file_ref(&enums::MessageContent::MessageVideo(video)),
        (Some(22), Some(500)),
        "expected_size wins for video"
    );

    let document = tt::MessageDocument {
        document: tt::Document {
            file_name: String::new(),
            mime_type: String::new(),
            minithumbnail: None,
            thumbnail: None,
            document: file(33, 700),
        },
        caption: Default::default(),
    };
    assert_eq!(
        crate::tdlib_engine::media_file_ref(&enums::MessageContent::MessageDocument(document)),
        (Some(33), Some(700))
    );

    let empty_photo = tt::MessagePhoto::default();
    assert_eq!(
        crate::tdlib_engine::media_file_ref(&enums::MessageContent::MessagePhoto(empty_photo)),
        (None, None),
        "no sizes means no file identity"
    );
}

