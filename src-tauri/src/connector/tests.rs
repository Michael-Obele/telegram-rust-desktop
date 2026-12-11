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
use super::{RpcError, dispatch, registered_methods, reset_seq_for_tests};
use crate::engine::{Engine, MockEngine, SPIKE_CHAT_ID};
use crate::secrets::InMemorySecretStore;
use crate::types::AuthState;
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
fn fixtures_cover_registry_and_dispatch_shapes() {
    let _guard = send_lock().lock().expect("send lock");
    let methods = registered_methods();
    assert_eq!(methods.len(), 20, "registry size (batch 1: 8, C4: +3, C4-open: +9)");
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
    let resolved = resolve_peer(&engine, &peer_object_for_dialog(&news)).expect("resolve news");
    assert_eq!(resolved.chat_id, "c-news");
}

#[test]
fn send_message_envelope_shape_and_seq() {
    let _guard = send_lock().lock().expect("send lock");
    reset_seq_for_tests();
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
    assert_eq!(first["seq"], 1, "connector counter starts at 1");
    assert_eq!(first["updates"][0]["_"], "updateNewMessage");
    assert_eq!(first["updates"][0]["pts"], 1);
    assert_eq!(first["updates"][0]["pts_count"], 1);
    let tl_message = &first["updates"][0]["message"];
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
    assert_eq!(second["updates"][0]["pts"], 2);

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
fn get_password_mock_shape_has_no_password() {
    // MockEngine reports engine_info.kind == "mock", so the handler must
    // return the JS-mock no-password shape: pFlags WITHOUT has_password
    // (layer.d.ts AccountPassword: has_password is an optional pFlag),
    // Unknown algos, 32 zero secure_random bytes. Web K skips its 2FA
    // SRP card on exactly this shape in spike mode.
    let engine = engine_for_setup("wait_password");
    assert_eq!(engine.engine_info().expect("info").kind, "mock");
    let value = dispatch(&engine, "account.getPassword", json!({})).expect("getPassword");
    assert_eq!(value["_"], "account.password");
    assert!(
        value["pFlags"].get("has_password").is_none(),
        "mock shape must omit has_password: {value}"
    );
    assert_eq!(value["new_algo"], json!({"_": "passwordKdfAlgoUnknown"}));
    assert_eq!(
        value["new_secure_algo"],
        json!({"_": "securePasswordKdfAlgoUnknown"})
    );
    assert_eq!(
        value["secure_random"],
        Value::Array(vec![Value::from(0); 32]),
        "mock secure_random is 32 zero bytes (JS mock Uint8Array(32))"
    );
    assert!(value.get("current_algo").is_none());
    assert!(value.get("srp_B").is_none());
}

#[test]
fn password_algo_real_path_params_pass_srp_shape_checks() {
    // The non-mock (real/TDLib) branch of account_get_password keeps the
    // full SRP parameter set: known DH prime (256 bytes), g=3, 32-byte
    // salts -- the checks webk srp.ts computeSRP performs on shape.
    // Exercised directly on the builder since MockEngine always takes
    // the mock branch above.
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
fn sign_in_wrong_code_then_password_needed() {
    let engine = engine_for_setup("wait_code");
    let wrong = dispatch(
        &engine,
        "auth.signIn",
        json!({"phone_number": TEST_PHONE, "phone_code_hash": "x", "phone_code": "99999"}),
    )
    .expect_err("wrong code must fail");
    assert_eq!(wrong.code, 400);
    assert_eq!(wrong.error_type(), "PHONE_CODE_INVALID");

    let right = dispatch(
        &engine,
        "auth.signIn",
        json!({"phone_number": TEST_PHONE, "phone_code_hash": "x", "phone_code": "12345"}),
    )
    .expect_err("correct mock code must route to the password step");
    assert_eq!(right.code, 401);
    assert_eq!(right.error_type(), "SESSION_PASSWORD_NEEDED");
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
    assert_eq!(first["_"], "messages.messages");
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
        json!({"peer": peer, "offset_id": 59, "limit": 2}),
    )
    .expect("second page");
    let second_ids: Vec<i64> = second["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["id"].as_i64().expect("id"))
        .collect();
    assert_eq!(second_ids, vec![58, 57]);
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
    let _guard = send_lock().lock().expect("send lock");
    reset_seq_for_tests();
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
        json!({"channel": {"_": "inputChannel", "channel_id": channel_id_for_chat("c-news"), "access_hash": 0}}),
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
        json!({"channel": {"_": "inputPeerUser", "user_id": user_id_for_chat("c-alice"), "access_hash": 0}}),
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
