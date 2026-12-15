//! Batch-1 handlers: one function per REGISTRY row, translating TL params
//! to Engine calls and TL results to builders::* shapes. Field names on
//! both sides follow webk/src/layer.d.ts (snake_case TL names in params
//! and results; ids may arrive as numbers or decimal strings).

use super::builders::*;
use super::{
    RpcError, bump_pts, bump_pts_and_seq, bump_pts_to_at_least, current_pts, current_seq,
    map_engine_error,
};
use crate::engine::Engine;
use crate::types::{AuthState, DialogSummary, Message as EngineMessage};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn is_mock_engine(engine: &dyn Engine) -> bool {
    engine
        .engine_info()
        .map(|info| info.kind == "mock")
        .unwrap_or(false)
}

/// TL auth.authorization ({_: auth.authorization, pFlags, user}) for the
/// signed-in self user; shared by signIn (mock) and checkPassword.
fn authorization_object(engine: &dyn Engine) -> Value {
    json!({
        "_": "auth.authorization",
        "pFlags": {},
        "user": self_user_object(engine, now_sec()),
    })
}

fn as_object(params: &Value) -> Result<&Map<String, Value>, RpcError> {
    params
        .as_object()
        .ok_or_else(|| RpcError::bad_request_detail("INVALID_PARAMS", "params must be an object"))
}

fn req_str(params: &Map<String, Value>, keys: &[&str], token: &str) -> Result<String, RpcError> {
    for key in keys {
        if let Some(value) = params.get(*key).and_then(Value::as_str) {
            if !value.trim().is_empty() {
                return Ok(value.to_string());
            }
        }
    }
    Err(RpcError::bad_request_detail(
        token,
        format!("missing or empty {}", keys.join("/")),
    ))
}

fn opt_i64(params: &Map<String, Value>, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| params.get(*key))
        .and_then(parse_i64_value)
}

fn opt_bool(params: &Map<String, Value>, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn param_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// auth.sendCode: params {phone_number, api_id, api_hash, settings}.
/// Engine: auth_submit("phone", phone_number) (wait_phone -> wait_code;
/// a second sendCode in wait_code is the engine resend transition).
/// Result: {_: auth.sentCode, type: {_: <auth.sentCodeType*> from TDLib's
/// AuthenticationCodeType, length: the code length TDLib reported or 5 when
/// unknown}, phone_code_hash, timeout, phone_number}. phone_code_hash is a
/// deterministic connector-local round-trip token: TDLib's JSON API exposes
/// no real hash, the mock signIn ignores it, and TDLib never reads it back.
/// If the engine is still in wait_credentials and the caller supplied
/// api_id/api_hash (Web K always does, from build-time env), bootstrap
/// credentials first so a cold engine can log in through TL alone.
pub fn auth_send_code(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let phone_number = req_str(
        params,
        &["phone_number", "phoneNumber"],
        "PHONE_NUMBER_INVALID",
    )
    .map_err(|_| RpcError::bad_request("PHONE_NUMBER_INVALID"))?;
    if matches!(engine.auth_state_get(), Ok(AuthState::WaitCredentials)) {
        let api_id = params.get("api_id").and_then(param_string);
        let api_hash = params.get("api_hash").and_then(Value::as_str);
        if let (Some(api_id), Some(api_hash)) = (api_id, api_hash) {
            engine
                .credentials_set(api_id.trim(), api_hash.trim())
                .map_err(|err| map_engine_error(err, Some("INVALID_PARAMS")))?;
        }
    }
    let state = engine.auth_submit("phone", &phone_number).map_err(|err| {
        if err.code == "invalid_input" {
            RpcError::bad_request_detail("PHONE_NUMBER_INVALID", err.message.clone())
        } else {
            map_engine_error(err, Some("AUTH_NOT_READY"))
        }
    })?;
    let (timeout, code_type, code_length) = match state {
        AuthState::WaitCode { resend_in_sec, code_type, code_length, .. } => {
            (i64::from(resend_in_sec), code_type, code_length)
        }
        _ => {
            return Err(RpcError::bad_request_detail(
                "AUTH_NOT_READY",
                "sendCode did not reach wait_code",
            ));
        }
    };
    let phone_code_hash = format!("{:x}", fnv1a64(&phone_number));
    let code_length = if code_length > 0 { code_length } else { 5 };
    Ok(json!({
        "_": "auth.sentCode",
        "type": {"_": code_type_tag(&code_type), "length": code_length},
        "phone_code_hash": phone_code_hash,
        "timeout": timeout,
        "phone_number": phone_number,
    }))
}

/// Build the TL sentCodeType constructor from the wire code type reported
/// by TDLib ("app", "sms", "call", "flash_call", "fragment_sms",
/// "email_code"). Unknown/empty falls back to App, today's shape.
fn code_type_tag(code_type: &str) -> String {
    let mut tag = String::from("auth.sentCodeType");
    for word in code_type.split('_').filter(|part| !part.is_empty()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            tag.push(first.to_ascii_uppercase());
            tag.push_str(&chars.as_str().to_ascii_lowercase());
        }
    }
    if tag == "auth.sentCodeType" {
        tag.push_str("App");
    }
    tag
}

/// auth.signIn: params {phone_number, phone_code_hash, phone_code}
/// (also accepts code, and email_verification.code for shape parity).
/// Engine: auth_submit("code", code), mock code "12345" -> wait_password.
/// Forge spec: on a MOCK engine (engine_info.kind == "mock") a correct
/// code returns auth.authorization directly (no 401, no password card).
/// On a non-mock engine a correct code still returns 401
/// SESSION_PASSWORD_NEEDED, the real TL signal Web K AuthCodeCard
/// catches to open the password card (auth.checkPassword completes it).
/// Already-Ready after submit returns auth.authorization on any engine.
/// Wrong code -> 400 PHONE_CODE_INVALID.
pub fn auth_sign_in(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let code = params
        .get("phone_code")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| params.get("code").and_then(Value::as_str))
        .or_else(|| {
            params
                .get("email_verification")
                .and_then(|value| value.get("code"))
                .and_then(Value::as_str)
        })
        .ok_or_else(|| RpcError::bad_request("PHONE_CODE_EMPTY"))?;
    let state = engine.auth_submit("code", code).map_err(|err| {
        if err.code == "invalid_code" {
            RpcError::bad_request_detail("PHONE_CODE_INVALID", "invalid login code")
        } else {
            map_engine_error(err, Some("AUTH_NOT_READY"))
        }
    })?;
    match state {
        AuthState::WaitPassword if is_mock_engine(engine) => {
            // Mock mode skips the 2FA card (above), so drive the engine to
            // Ready here — authorization_object must not leave it parked in
            // wait_password (persisted state would resurrect the card).
            engine
                .auth_submit("password", "connector-mock")
                .map_err(|err| map_engine_error(err, Some("AUTH_NOT_READY")))?;
            Ok(authorization_object(engine))
        },
        AuthState::WaitPassword => Err(RpcError::new(
            401,
            "SESSION_PASSWORD_NEEDED cloud password required after login code",
        )),
        AuthState::Ready => Ok(authorization_object(engine)),
        _ => Err(RpcError::bad_request_detail(
            "AUTH_NOT_READY",
            "signIn did not reach wait_password or ready",
        )),
    }
}

/// auth.checkPassword: params {password: InputCheckPasswordSRP}
/// (layer.d.ts AuthCheckPassword). Forge spec: accept ANY proof shape
/// (the SRP fields are not inspected; the mock/real-TDLib password check
/// happens engine-side behind Engine::auth_submit), drive the engine
/// password submit when it sits in wait_password, and return
/// auth.authorization. Idempotent when already Ready (no submit). Any
/// other engine state is an honest 400 AUTH_NOT_READY.
pub fn auth_check_password(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    // The Web K connector patch forwards the plaintext password as
    // password_plain (local IPC only): TDLib checkAuthenticationPassword
    // needs it, and the SRP proof in params.password is one-way. Mock
    // engines ignore the value and accept any proof, as before.
    let plain = params.get("password_plain").and_then(Value::as_str).map(str::to_string);
    match engine.auth_state_get().map_err(|err| map_engine_error(err, Some("AUTH_NOT_READY")))? {
        AuthState::Ready => Ok(authorization_object(engine)),
        AuthState::WaitPassword => {
            let value = match plain {
                Some(p) if !p.trim().is_empty() => p,
                _ if is_mock_engine(engine) => "connector-check-password".to_string(),
                _ => {
                    return Err(RpcError::bad_request_detail(
                        "PASSWORD_REQUIRED",
                        "cloud password is required",
                    ))
                }
            };
            engine
                .auth_submit("password", &value)
                .map_err(|err| map_engine_error(err, Some("AUTH_NOT_READY")))?;
            Ok(authorization_object(engine))
        }
        _ => Err(RpcError::bad_request_detail(
            "AUTH_NOT_READY",
            "checkPassword requires wait_password or ready",
        )),
    }
}

/// Known-good 2048-bit DH prime (webk/src/lib/crypto/dhValidation.ts,
/// KNOWN_DH_PRIME_HEX from core.telegram.org/mtproto/security_guidelines).
const KNOWN_DH_PRIME_HEX: &str = concat!(
    "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f",
    "48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c37",
    "20fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f64",
    "2477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4",
    "a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754",
    "fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4",
    "e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f",
    "0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b",
);

fn hex_bytes(hex: &str) -> Vec<u8> {
    debug_assert!(hex.len() % 2 == 0);
    (0..hex.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

/// Deterministic mock bytes via a splitmix64 stream seeded by fnv1a64.
/// Salts here are not secrets and prove nothing (see account_get_password).
fn deterministic_bytes(seed: &str, len: usize) -> Vec<u8> {
    let mut state = fnv1a64(seed);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state = state.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^= z >> 31;
        out.extend_from_slice(&z.to_be_bytes());
    }
    out.truncate(len);
    if out.iter().all(|byte| *byte == 0) && !out.is_empty() {
        out[0] = 1;
    }
    out
}

pub(crate) fn password_algo() -> Value {
    json!({
        "_": "passwordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow",
        "salt1": deterministic_bytes("connector:getPassword:salt1", 32),
        "salt2": deterministic_bytes("connector:getPassword:salt2", 32),
        "g": 3,
        "p": hex_bytes(KNOWN_DH_PRIME_HEX),
    })
}

/// account.getPassword: no params. Forge spec: ONE parseable shape for
/// every engine (mock included), per layer.d.ts:5513 AccountPassword:
/// pFlags.has_password true, current_algo/new_algo the SHA256-PBKDF2
/// ModPow algo (layer.d.ts:9567: salt1/salt2 byte arrays, g, p),
/// srp_B, srp_id 0, hint "", new_secure_algo the layer
/// SecurePasswordKdfAlgoPBKDF2HMACSHA512iter100000 (:9586) with salt,
/// secure_random bytes. Byte fields are JSON number arrays (the C3
/// shim converts them to Uint8Array).
///
/// SRP reality check (webk/src/lib/crypto/srp.ts:59-68 computeSRP):
/// the JS path validates p/g (fast path: known prime above + g=3) and
/// REQUIRES 248 <= len(srp_B) <= 256 and 0 < B < p, throwing otherwise
/// BEFORE auth.checkPassword is reached (passwordManager.ts:70-88).
/// So srp_B is the 256-byte big-endian encoding of 2, not a [0]
/// placeholder: the shape must survive untouched computeSRP. srp_B is
/// NOT g^b mod p for any password the engine knows; completion goes
/// through auth.checkPassword, which accepts any proof engine-side.

/// auth.exportLoginToken: real QR login token from the engine (TDLib
/// waitOtherDeviceConfirmation link). Engines without QR support return
/// QR_LOGIN_UNSUPPORTED instead of ever fabricating a token: a fabricated
/// token makes the phone report auth token invalid because Telegram never
/// issued it. Once authorized (scan confirmed on the phone), returns
/// auth.loginTokenSuccess so the Web K QR card can finish into the IM.
pub fn auth_export_login_token(engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    if matches!(engine.auth_state_get(), Ok(AuthState::Ready)) {
        return Ok(json!({
            "_": "auth.loginTokenSuccess",
            "authorization": authorization_object(engine),
        }));
    }
    // QR confirmed on the phone but the account has a cloud password:
    // TDLib now sits in wait_password. Tell Web K to show its password
    // card instead of issuing QR tokens (issuing again would also trip
    // the engine mode-switch restart, wiping the pending login).
    if matches!(engine.auth_state_get(), Ok(AuthState::WaitPassword))
        && engine.auth_qr_pending()
    {
        return Err(RpcError::new(
            401,
            "SESSION_PASSWORD_NEEDED cloud password required after login code",
        ));
    }
    if matches!(engine.auth_state_get(), Ok(AuthState::WaitCredentials)) {
        let api_id = _params.get("api_id").and_then(param_string);
        let api_hash = _params.get("api_hash").and_then(Value::as_str);
        if let (Some(api_id), Some(api_hash)) = (api_id, api_hash) {
            engine
                .credentials_set(api_id.trim(), api_hash.trim())
                .map_err(|err| map_engine_error(err, Some("QR_LOGIN_UNSUPPORTED")))?;
        }
    }
    let link = engine
        .auth_qr_link()
        .map_err(|err| map_engine_error(err, Some("QR_LOGIN_UNSUPPORTED")))?;
    let token = crate::tdlib_engine::parse_qr_link_token(&link).ok_or_else(|| {
        RpcError::bad_request_detail("QR_LOGIN_UNSUPPORTED", "engine returned an unusable qr link")
    })?;
    Ok(json!({
        "_": "auth.loginToken",
        "token": token,
        "expires": now_sec() + 15,
    }))
}

pub fn account_get_password(_engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    let algo = password_algo();
    let mut srp_b = vec![0u8; 256];
    srp_b[255] = 2;
    Ok(json!({
        "_": "account.password",
        "pFlags": {"has_password": true},
        "current_algo": algo.clone(),
        "srp_B": srp_b,
        "srp_id": 0,
        "hint": "",
        "new_algo": algo,
        "new_secure_algo": {
            "_": "securePasswordKdfAlgoPBKDF2HMACSHA512iter100000",
            "salt": deterministic_bytes("connector:getPassword:secure_salt", 32),
        },
        "secure_random": deterministic_bytes("connector:getPassword:secure_random", 32),
    }))
}

fn top_message(engine: &dyn Engine, chat_id: &str) -> Option<EngineMessage> {
    engine
        .chat_history_load(chat_id, None, 1)
        .ok()
        .and_then(|mut messages| messages.pop())
}

/// messages.getDialogs: params {folder_id, offset_date, offset_id,
/// offset_peer, limit, hash, exclude_pinned}. Engine: dialogs_load per
/// folder, filtered here (folder_id 1 = archived only, otherwise
/// archived excluded; engine "all" includes archived). Paging is by
/// cursor position: offset_id is the top_message of the last dialog of
/// the previous page (Web K getDialogsPaginationOffsets), matched with
/// offset_peer when present; the page starts after it. offset_date is
/// accepted and ignored in batch 1 (anchor is id/peer, matching the
/// Web K pagination offsets). Result is messages.dialogsSlice with
/// count when truncated, else messages.dialogs; each dialog carries its
/// real top message object in messages[].
pub fn messages_get_dialogs(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let folder_id = opt_i64(params, &["folder_id"]).unwrap_or(0);
    let limit = opt_i64(params, &["limit"]).unwrap_or(100).clamp(1, 200) as usize;
    let offset_id = opt_i64(params, &["offset_id"]).unwrap_or(0);
    let exclude_pinned = opt_bool(params, "exclude_pinned");
    let all = all_dialogs(engine)?;
    let filtered: Vec<DialogSummary> = all
        .into_iter()
        .filter(|dialog| {
            if folder_id == 1 {
                dialog.archived
            } else {
                !dialog.archived
            }
        })
        .filter(|dialog| !(exclude_pinned && dialog.pinned))
        .collect();
    // Resolve tops once; cursor matching needs them.
    let mut with_tops: Vec<(DialogSummary, Option<EngineMessage>)> =
        Vec::with_capacity(filtered.len());
    for dialog in filtered {
        let top = top_message(engine, &dialog.chat_id);
        with_tops.push((dialog, top));
    }
    let total = with_tops.len();
    let mut start = 0usize;
    if offset_id != 0 {
        let offset_peer = params.get("offset_peer");
        if let Some(pos) = with_tops.iter().position(|(dialog, top)| {
            let top_id = top
                .as_ref()
                .map(|message| tl_message_id(message))
                .unwrap_or(0);
            if top_id != offset_id {
                return false;
            }
            match offset_peer {
                None => true,
                Some(peer) => {
                    // inputPeerEmpty / self tags / absent peer match any anchor
                    // (strict resolve_peer would synth a self dialog that
                    // matches no real dialog, so handle them before it).
                    if matches!(
                        peer.get("_").and_then(Value::as_str),
                        Some("inputPeerEmpty" | "inputPeerSelf" | "inputUserSelf")
                    ) {
                        true
                    } else {
                        resolve_peer_with_dialogs(std::slice::from_ref(dialog), peer).is_ok()
                    }
                }
            }
        }) {
            start = pos + 1;
        }
    }
    let end = (start + limit).min(total);
    let page = &with_tops[start..end];
    let dialogs: Vec<Value> = page
        .iter()
        .map(|(dialog, top)| dialog_object(dialog, top.as_ref().map(|message| message.id.as_str())))
        .collect();
    let messages: Vec<Value> = page
        .iter()
        .filter_map(|(dialog, top)| {
            top.as_ref()
                .map(|message| message_object(message, Some(dialog)))
        })
        .collect();
    let now = now_sec();
    let mut users: Vec<Value> = Vec::new();
    let mut chats: Vec<Value> = Vec::new();
    for (dialog, _) in page {
        if dialog.kind == "user" {
            users.push(user_object_for_dialog(dialog, now));
        } else if let Some(chat) = chat_object_for_dialog(dialog) {
            chats.push(chat);
        }
    }
    if end < total {
        Ok(json!({
            "_": "messages.dialogsSlice",
            "count": total,
            "dialogs": dialogs,
            "messages": messages,
            "chats": chats,
            "users": users,
        }))
    } else {
        Ok(json!({
            "_": "messages.dialogs",
            "dialogs": dialogs,
            "messages": messages,
            "chats": chats,
            "users": users,
        }))
    }
}

fn collect_users_and_chats(
    engine: &dyn Engine,
    dialog: &DialogSummary,
    messages: &[EngineMessage],
    now: i64,
) -> (Vec<Value>, Vec<Value>) {
    let mut users: Vec<Value> = Vec::new();
    let mut seen_user_ids: Vec<i64> = Vec::new();
    let push_user = |value: Value, users: &mut Vec<Value>, seen: &mut Vec<i64>| {
        let id = value.get("id").and_then(Value::as_i64).unwrap_or(-1);
        if !seen.contains(&id) {
            seen.push(id);
            users.push(value);
        }
    };
    if dialog.kind == "user" {
        push_user(
            user_object_for_dialog(dialog, now),
            &mut users,
            &mut seen_user_ids,
        );
    }
    for message in messages {
        let author = author_user_object_for(engine, message, Some(dialog), now);
        push_user(author, &mut users, &mut seen_user_ids);
    }
    let mut chats = Vec::new();
    if let Some(chat) = chat_object_for_dialog(dialog) {
        chats.push(chat);
    }
    (users, chats)
}

/// messages.getHistory: params {peer, offset_id, offset_date,
/// add_offset, limit, max_id, min_id, hash}. Engine:
/// chat_history_load(chat, before, fetch) where before derives from
/// offset_id (0 = newest page). Engine returns ascending; TL returns
/// descending, so the page is reversed. add_offset skips that many
/// newest-first entries of the matching set (below offset_id).
/// max_id/min_id/offset_date are accepted and ignored (documented
/// limit). When more messages remain below the page the result is
/// messages.messagesSlice {count: total matching below offset_id,
/// messages, topics, chats, users} (layer.d.ts:2720; mirrors the JS
/// mock bridge slice rule); otherwise messages.messages
/// {messages, topics, chats, users} with the peer chat/user plus
/// every distinct message author in users[].
pub fn messages_get_history(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let dialog = resolve_peer(engine, peer)?;
    let limit = opt_i64(params, &["limit"]).unwrap_or(20).clamp(1, 1000);
    let add_offset = opt_i64(params, &["add_offset"]).unwrap_or(0).max(0);
    let offset_id = opt_i64(params, &["offset_id"]).unwrap_or(0);
    let before_id = if offset_id != 0 {
        Some(engine_message_id_for_tl(&dialog.chat_id, offset_id))
    } else {
        None
    };
    // One extra row past the page detects "more remain" without a
    // second load in the common case; the engine caps loads at 10000.
    let fetch = (limit + add_offset + 1).clamp(1, 10_000);
    let mut fetched = engine
        .chat_history_load(&dialog.chat_id, before_id.as_deref(), fetch)
        .map_err(|err| map_engine_error(err, Some("MESSAGE_ID_INVALID")))?;
    fetched.reverse();
    let fetched_len = fetched.len() as i64;
    let has_more = fetched_len > add_offset + limit;
    let page: Vec<EngineMessage> = fetched
        .into_iter()
        .skip(add_offset as usize)
        .take(limit as usize)
        .collect();
    let tl_messages: Vec<Value> = page
        .iter()
        .map(|message| message_object(message, Some(&dialog)))
        .collect();
    let (users, chats) = collect_users_and_chats(engine, &dialog, &page, now_sec());
    if has_more {
        // count = total matching below offset_id (mock-scale exact;
        // capped by the engine 10000 load limit on huge histories).
        let count = if fetch >= 10_000 {
            fetched_len
        } else {
            engine
                .chat_history_load(&dialog.chat_id, before_id.as_deref(), 10_000)
                .map_err(|err| map_engine_error(err, Some("MESSAGE_ID_INVALID")))?
                .len() as i64
        };
        return Ok(json!({
            "_": "messages.messagesSlice",
            "pFlags": {},
            "count": count,
            "messages": tl_messages,
            "topics": [],
            "chats": chats,
            "users": users,
        }));
    }
    Ok(json!({
        "_": "messages.messages",
        "messages": tl_messages,
        "topics": [],
        "chats": chats,
        "users": users,
    }))
}

/// users.getUsers: params {id: [InputUser]}. Result is a bare TL array
/// of user objects (handler result type Array<User> in layer.d.ts).
/// inputUserSelf -> self; known user dialogs -> full user objects;
/// unknown numeric ids -> {_: userEmpty, id}. Forge spec: at most 100
/// ids (else 400) and every id must be integral i64 (else 400
/// USER_ID_INVALID via user_object_for_input_user/parse_i64_value).
pub fn users_get_users(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let ids = params
        .get("id")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::bad_request_detail("INVALID_PARAMS", "missing id array"))?;
    if ids.len() > 100 {
        return Err(RpcError::bad_request_detail(
            "INVALID_PARAMS",
            format!("too many ids: {} exceeds max 100", ids.len()),
        ));
    }
    let now = now_sec();
    let mut out = Vec::with_capacity(ids.len());
    for input in ids {
        out.push(user_object_for_input_user(engine, input, now)?);
    }
    Ok(Value::Array(out))
}

/// messages.readHistory: params {peer, max_id}. Result:
/// messages.affectedMessages {pts, pts_count: 1, offset: 0} where pts
/// is the bumped pts counter ONLY (seq untouched, forge spec; offset
/// is per the spec shape even though layer.d.ts:5398 affectedMessages
/// has no offset field - extra keys are ignored by Web K). Deviation:
/// the Engine trait has no
/// read-marking operation, so this validates the peer, consumes a pts,
/// and changes nothing in engine state (unread counts stay as seeded).
/// Web K applies its own local read state from the returned pts
/// (updatePts), so the UI clears locally; a later batch should add the
/// engine op behind this row rather than fake success silently - the
/// pts consumption is the only visible effect and is documented here.
pub fn messages_read_history(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let _dialog = resolve_peer(engine, peer)?;
    // max_id is accepted in numeric or string form and otherwise ignored:
    // there is no engine read cursor to advance (see doc comment above).
    let _ = opt_i64(params, &["max_id"]);
    Ok(json!({
        "_": "messages.affectedMessages",
        "pts": bump_pts(),
        "pts_count": 1,
        "offset": 0,
    }))
}

/// random_id validation (forge spec: integral i64). JSON numbers must
/// be integral i64 (parse_i64_value). One documented extension: Web K
/// randomLong() returns a decimal STRING (webk/src/helpers/random.ts:
/// 14-16) and layer.d.ts MessagesSendMessage.random_id is
/// string|number, so a decimal string parsing to i64 is accepted and
/// echoed VERBATIM (JS pending keys are the original string; converting
/// via f64 would lose precision above 2^53 and break pairing). Floats,
/// non-numeric strings, bools, and i64-overflowing values are 400.
fn validated_random_id(params: &Map<String, Value>) -> Result<(i64, Value), RpcError> {
    let value = params.get("random_id").ok_or_else(|| {
        RpcError::bad_request_detail("RANDOM_ID_INVALID", "missing random_id")
    })?;
    let parsed = parse_i64_value(value).or_else(|| match value {
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    });
    match parsed {
        Some(id) => Ok((id, value.clone())),
        None => Err(RpcError::bad_request_detail(
            "RANDOM_ID_INVALID",
            "random_id must be an integral i64",
        )),
    }
}

/// Bounded send dedup (forge spec: 1024 entries, FIFO eviction).
/// A replay hit does not refresh order (FIFO, not LRU).
const SENT_DEDUP_CAP: usize = 1024;

struct SentDedup {
    map: HashMap<(String, i64), Value>,
    order: VecDeque<(String, i64)>,
}

impl SentDedup {
    fn insert(&mut self, key: (String, i64), value: Value) {
        if self.map.contains_key(&key) {
            self.map.insert(key, value);
            return;
        }
        while self.map.len() >= SENT_DEDUP_CAP {
            match self.order.pop_front() {
                Some(old) => {
                    self.map.remove(&old);
                }
                None => break,
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }
}

fn sent_dedup() -> &'static Mutex<SentDedup> {
    static DEDUP: OnceLock<Mutex<SentDedup>> = OnceLock::new();
    DEDUP.get_or_init(|| {
        Mutex::new(SentDedup {
            map: HashMap::new(),
            order: VecDeque::new(),
        })
    })
}

#[cfg(test)]
pub(crate) fn reset_dedup_for_tests() {
    if let Ok(mut cache) = sent_dedup().lock() {
        cache.map.clear();
        cache.order.clear();
    }
}

fn reply_engine_id(params: &Map<String, Value>, chat_id: &str) -> Option<String> {
    let tl_id = match params.get("reply_to") {
        Some(Value::Object(reply)) => reply
            .get("reply_to_msg_id")
            .or_else(|| reply.get("msg_id"))
            .or_else(|| reply.get("id"))
            .and_then(parse_i64_value),
        Some(other) => parse_i64_value(other),
        None => None,
    }
    .or_else(|| opt_i64(params, &["reply_to_msg_id"]));
    tl_id.map(|id| engine_message_id_for_tl(chat_id, id))
}

/// messages.sendMessage: params {peer, message, random_id, reply_to}.
/// Engine: message_send(chat, text, reply). Counters (forge spec):
/// pts += 1 AND seq += 1 (separate counters). Result is a TL Updates
/// envelope {_: updates, updates, users, chats, date, seq} with
/// seq = seq counter, the new-message update carrying pts = pts
/// counter with pts_count 1, and message.random_id echoing the
/// validated params.random_id verbatim.
///
/// Pairing combo (verified against appMessagesManager, adjusting the
/// spec's updateShortSentMessage element): updates =
/// [updateMessageID{id, random_id} FIRST, updateNewMessage |
/// updateNewChannelMessage{message, pts, pts_count:1}]. Code proof:
/// onUpdateMessageId (:11504) is what sets pendingByMessageId from
/// pendingByRandomId, letting checkPendingMessage finalize the
/// optimistic bubble; an updateShortSentMessage INSIDE an envelope
/// pairs nothing (apiUpdatesManager.processUpdateMessage has no case
/// for it and no listener is registered for it), and a top-level
/// updateShortSentMessage (:3494) synthesizes the same pair locally
/// from the pending copy but carries no envelope seq. The JS mock
/// bridge implements this identical combo.
///
/// random_id dedup (CONNECTOR-SEAM.md section 10.3): a repeat send
/// with the same (chat, random_id) replays the stored envelope
/// verbatim instead of sending twice. The map is process-global and
/// bounded at 1024 FIFO-evict entries (forge spec); a real account
/// must replace it with engine-side idempotency.
pub fn messages_send_message(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let dialog = resolve_peer(engine, peer)?;
    let text = req_str(params, &["message"], "MESSAGE_REQUIRED")?;
    let (random_id, random_id_value) = validated_random_id(params)?;
    if let Ok(cache) = sent_dedup().lock() {
        if let Some(previous) = cache.map.get(&(dialog.chat_id.clone(), random_id)) {
            return Ok(previous.clone());
        }
    }
    let reply_to_id = reply_engine_id(params, &dialog.chat_id);
    let sent = engine
        .message_send(&dialog.chat_id, &text, reply_to_id.as_deref())
        .map_err(|err| {
            let token = if err.message.contains("unknown chat") {
                "PEER_ID_INVALID"
            } else if err.message.contains("unknown message")
                || err.message.contains("different chat")
            {
                "MESSAGE_ID_INVALID"
            } else {
                "INVALID_PARAMS"
            };
            map_engine_error(err, Some(token))
        })?;
    let dialog_after = engine
        .dialog_get(&sent.chat_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| dialog.clone());
    let (pts, seq) = bump_pts_and_seq();
    let mut tl_message = message_object(&sent, Some(&dialog_after));
    if let Some(object) = tl_message.as_object_mut() {
        object.insert("random_id".to_string(), random_id_value.clone());
    }
    let sent_id = tl_message.get("id").cloned().unwrap_or_else(|| json!(0));
    let update_tag = if dialog_after.kind == "channel" {
        "updateNewChannelMessage"
    } else {
        "updateNewMessage"
    };
    let now = now_sec();
    let mut users = vec![self_user_object(engine, now)];
    if dialog_after.kind == "user" {
        users.push(user_object_for_dialog(&dialog_after, now));
    }
    let mut chats = Vec::new();
    if let Some(chat) = chat_object_for_dialog(&dialog_after) {
        chats.push(chat);
    }
    let envelope = json!({
        "_": "updates",
        "updates": [
            {
                "_": "updateMessageID",
                "id": sent_id,
                "random_id": random_id_value.clone(),
            },
            {
                "_": update_tag,
                "message": tl_message,
                "pts": pts,
                "pts_count": 1,
            },
        ],
        "users": users,
        "chats": chats,
        "date": (sent.at / 1000).max(0),
        "seq": seq,
    });
    if let Ok(mut cache) = sent_dedup().lock() {
        cache.insert((dialog.chat_id.clone(), random_id), envelope.clone());
    }
    Ok(envelope)
}

/// updates.getState: no params, no error (Web K retries on error, so this
/// must never fail). Result is TL updates.state
/// (webk/src/layer.d.ts:4234: pts, qts, date, seq, unread_count - all
/// numbers): pts and seq are the SEPARATE connector counters (pts
/// advances on send/readHistory, seq only on send), qts is 0 (no
/// private-update queue), date is now, unread_count sums the engine
/// dialogs' unread counts (0 when the engine cannot list dialogs).
pub fn updates_get_state(engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    let pts = current_pts();
    let seq = current_seq();
    let unread_count: u64 = all_dialogs(engine)
        .map(|dialogs| dialogs.iter().map(|dialog| u64::from(dialog.unread)).sum())
        .unwrap_or(0);
    Ok(json!({
        "_": "updates.state",
        "pts": pts,
        "qts": 0,
        "date": now_sec(),
        "seq": seq,
        "unread_count": unread_count,
    }))
}

/// updates.getDifference: params {pts, date, qts, ...} (layer.d.ts:20554).
/// Empty difference (forge spec): no new messages/other updates. The
/// state pts is max(req pts, current pts) with the pts counter bumped
/// to req when req is ahead (bump_pts_to_at_least); seq is the current
/// seq counter, qts 0, unread_count 0. Both state and
/// intermediate_state carry the same state object: layer.d.ts:4256
/// updates.difference reads .state and apiUpdatesManager:480 selects
/// .state for a non-slice difference (intermediate_state is the
/// differenceSlice field, :4266), so a difference with only
/// intermediate_state would crash its nextState.seq read. The
/// new_update_ids/deleted_update_ids keys are spec extras (ignored by
/// Web K); new_encrypted_messages is the remaining layer field.
pub fn updates_get_difference(_engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let req_pts = opt_i64(params, &["pts"]).unwrap_or(0).max(0) as u64;
    let pts = bump_pts_to_at_least(req_pts);
    let state = json!({
        "_": "updates.state",
        "pts": pts,
        "qts": 0,
        "date": now_sec(),
        "seq": current_seq(),
        "unread_count": 0,
    });
    Ok(json!({
        "_": "updates.difference",
        "new_messages": [],
        "new_encrypted_messages": [],
        "new_update_ids": [],
        "deleted_update_ids": [],
        "other_updates": [],
        "chats": [],
        "users": [],
        "state": state.clone(),
        "intermediate_state": state,
    }))
}

/// updates.getChannelDifference (and its channels.getDifference alias):
/// params {channel, filter, pts, limit} (layer.d.ts:20988). Empty
/// channel difference per layer.d.ts:6245: updates.channelDifference
/// with pFlags.final true (terminates apiUpdatesManager:598 recursion
/// on !final), empty arrays, and pts echoing the request pts (falling
/// back to the account pts counter when absent/invalid; there is no
/// per-channel counter in the mock). The channel/filter params are
/// accepted and ignored: the mock has no pending channel updates.
pub fn updates_get_channel_difference(
    _engine: &dyn Engine,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let pts = opt_i64(params, &["pts"])
        .map(|req| req.max(0) as u64)
        .unwrap_or_else(current_pts);
    Ok(json!({
        "_": "updates.channelDifference",
        "pFlags": {"final": true},
        "pts": pts,
        "new_messages": [],
        "other_updates": [],
        "chats": [],
        "users": [],
    }))
}

/// contacts.getContacts: no params used (TL hash accepted and ignored).
/// Result is an empty TL contacts.contacts (webk/src/layer.d.ts:2629:
/// contacts, saved_count, users): appUsersManager.fillContacts iterates
/// contacts/users and reads saved_count, so all three fields are present.
pub fn contacts_get_contacts(_engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    Ok(json!({
        "_": "contacts.contacts",
        "contacts": [],
        "saved_count": 0,
        "users": [],
    }))
}

/// account.getContentSettings: no params. Result is TL
/// account.contentSettings (webk/src/layer.d.ts:10537) with pFlags
/// present and empty: both sensitive_enabled and sensitive_can_change
/// are absent (= off), which is exactly how Web K reads them
/// (appPrivacyManager.ts:73 reads pFlags.sensitive_enabled;
/// helpers/restrictions.ts makeIgnoredRestrictionReasons does the same).
pub fn account_get_content_settings(
    _engine: &dyn Engine,
    _params: &Value,
) -> Result<Value, RpcError> {
    Ok(json!({
        "_": "account.contentSettings",
        "pFlags": {},
    }))
}

/// help.getConfig: no params. Result is TL config (webk/src/layer.d.ts:4463):
/// every required field is present (date, expires, test_mode, this_dc,
/// dc_options, dc_txt_domain_name, sizes/timeouts/limits, me_url_prefix,
/// caption/message_length_max, webfile_dc_id) plus the pFlags object.
/// Web K awaits getConfig in chat-open-adjacent paths (input length
/// checks, send/forward/delete guards reading message_length_max,
/// forwarded_count_max, edit_time_limit), so METHOD_UNSUPPORTED here
/// breaks sends even where it does not block the open itself. Values are
/// the standard Telegram defaults for the single-DC connector (this_dc 2,
/// matching the fake networker's DEFAULT_DC_ID).
pub fn help_get_config(_engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    let now = now_sec();
    Ok(json!({
        "_": "config",
        "pFlags": {},
        "date": now,
        "expires": now + 86400,
        "test_mode": false,
        "this_dc": 2,
        "dc_options": [{
            "_": "dcOption",
            "pFlags": {},
            "id": 2,
            "ip_address": "127.0.0.1",
            "port": 443,
        }],
        "dc_txt_domain_name": "",
        "chat_size_max": 100,
        "megagroup_size_max": 200000,
        "forwarded_count_max": 100,
        "online_update_period_ms": 30000,
        "offline_blur_timeout_ms": 5000,
        "offline_idle_timeout_ms": 30000,
        "online_cloud_timeout_ms": 600000,
        "notify_cloud_delay_ms": 1000,
        "notify_default_delay_ms": 1000,
        "push_chat_period_ms": 1000,
        "push_chat_limit": 5,
        "edit_time_limit": 172800,
        "revoke_time_limit": 2147483647,
        "revoke_pm_time_limit": 2147483647,
        "rating_e_decay": 2419200,
        "stickers_recent_limit": 200,
        "channels_read_media_period": 30,
        "call_receive_timeout_ms": 20000,
        "call_ring_timeout_ms": 90000,
        "call_connect_timeout_ms": 30000,
        "call_packet_timeout_ms": 10000,
        "me_url_prefix": "https://t.me/",
        "caption_length_max": 1024,
        "message_length_max": 4096,
        "webfile_dc_id": 2,
        "suggested_lang_code": "en",
        "lang_pack_version": 1,
        "base_lang_pack_version": 1,
        "reactions_default": {"_": "reactionEmoji", "emoticon": "👍"},
    }))
}

/// help.getAppConfig: params {hash}. Result is TL help.appConfig
/// (webk/src/layer.d.ts:13091: hash + config JSONValue). TRACED BLOCKER
/// (C4-open): ChatInput.finishPeerChange awaits
/// apiManagerProxy.getAppConfig() inside its Promise.all
/// (webk/src/components/chat/input.ts:3348); that feeds
/// Chat.prepareFinishPeerChange's namedPromises (chat.ts:1553), awaited
/// by ChatBubbles.setPeer before the chat is mounted and the tab
/// switched. A METHOD_UNSUPPORTED rejection there therefore blocks the
/// dialog click from ever switching the right pane. The inner config is
/// Web K's MTAppConfig (webk/src/appConfig.d.ts): its only required
/// (non-optional) numeric fields are the five chatlist limits;
/// premium_purchase_blocked must be present-and-false shape (read as
/// !!appConfig.premium_purchase_blocked). Hash is pinned at 1 and the
/// full config is always returned (never appConfigNotModified), which
/// invokeApiHashable/processResult handle directly.
pub fn help_get_app_config(_engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    Ok(json!({
        "_": "help.appConfig",
        "hash": 1,
        "config": {
            "hash": 1,
            "premium_purchase_blocked": false,
            "chatlists_joined_limit_default": 5,
            "chatlists_joined_limit_premium": 5,
            "chatlist_invites_limit_default": 100,
            "chatlist_invites_limit_premium": 500,
            "chatlist_update_period": 300,
        },
    }))
}

/// messages.getAvailableReactions: params {hash}. Result is TL
/// messages.availableReactions (webk/src/layer.d.ts:11977: hash +
/// reactions). An AvailableReaction needs seven Document fields
/// (static_icon, appear/select/activate/effect/around animations,
/// center_icon); the mock has no documents to lend, so the list is
/// honestly empty (hash pinned 1, always the full form -- never
/// availableReactionsNotModified, whose processResult assumes
/// .reactions). Web K's getAvailableReactions iterates the list and
/// mirrors it; empty is a valid, renderable state.
pub fn messages_get_available_reactions(
    _engine: &dyn Engine,
    _params: &Value,
) -> Result<Value, RpcError> {
    Ok(json!({
        "_": "messages.availableReactions",
        "hash": 1,
        "reactions": [],
    }))
}

/// Fixed connector reaction set shared by getTopReactions /
/// getRecentReactions: Reaction.reactionEmoji needs only emoticon
/// (webk/src/layer.d.ts:12608).
const CONNECTOR_REACTION_EMOJIS: &[&str] = &["👍", "❤️", "🔥", "🎉", "👏", "😍", "🤔", "😮"];

fn messages_reactions_list(params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let limit = opt_i64(params, &["limit"]).unwrap_or(75).clamp(0, 75) as usize;
    let reactions: Vec<Value> = CONNECTOR_REACTION_EMOJIS
        .iter()
        .take(limit)
        .map(|emoticon| json!({"_": "reactionEmoji", "emoticon": emoticon}))
        .collect();
    Ok(json!({
        "_": "messages.reactions",
        "hash": 1,
        "reactions": reactions,
    }))
}

/// messages.getTopReactions: params {limit, hash}. Result is TL
/// messages.reactions (webk/src/layer.d.ts:12653: hash + reactions),
/// always the full form (see messages_get_available_reactions).
/// appReactionsManager.getReactions('top') reads .reactions via
/// invokeApiHashable; a NotModified answer is only safe with a cached
/// result, so the full list is always returned.
pub fn messages_get_top_reactions(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let _ = engine;
    messages_reactions_list(params)
}

/// messages.getRecentReactions: same TL shape as getTopReactions
/// (messages.reactions); the recent/top distinction is picker UX the
/// mock does not model, so both return the fixed connector set.
pub fn messages_get_recent_reactions(
    engine: &dyn Engine,
    params: &Value,
) -> Result<Value, RpcError> {
    let _ = engine;
    messages_reactions_list(params)
}

/// users.getFullUser: params {id: InputUser}. Result is TL
/// users.userFull (webk/src/layer.d.ts:11855: full_user, chats, users).
/// Resolved through the same user_object_for_input_user as
/// users.getUsers; an unknown id (userEmpty there) is an honest
/// USER_ID_INVALID here instead of a fabricated full user.
pub fn users_get_full_user(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let id = params
        .get("id")
        .ok_or_else(|| RpcError::bad_request_detail("USER_ID_INVALID", "missing id"))?;
    let user = user_object_for_input_user(engine, id, now_sec())?;
    if user.get("_").and_then(Value::as_str) == Some("userEmpty") {
        return Err(RpcError::bad_request_detail(
            "USER_ID_INVALID",
            "unknown user id",
        ));
    }
    Ok(json!({
        "_": "users.userFull",
        "full_user": user_full_object(&user),
        "chats": [],
        "users": [user],
    }))
}

/// channels.getFullChannel: params {channel: InputChannel}. Result is
/// TL messages.chatFull (webk/src/layer.d.ts:2777: full_chat, chats,
/// users) with a channelFull full_chat. Basic-group dialogs are
/// rejected with CHANNEL_INVALID (Web K asks messages.getFullChat for
/// those instead, appProfileManager.getChatFull).
pub fn channels_get_full_channel(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let channel = params
        .get("channel")
        .ok_or_else(|| RpcError::bad_request_detail("CHANNEL_INVALID", "missing channel"))?;
    // TL param here is InputChannel (layer.d.ts:6175), not an InputPeer;
    // strict resolve_peer only takes inputPeerChannel, so translate the
    // fields verbatim (hash still checked against the minted value).
    let channel_owned = if channel.get("_").and_then(Value::as_str) == Some("inputChannel") {
        json!({
            "_": "inputPeerChannel",
            "channel_id": channel.get("channel_id").cloned().unwrap_or(Value::Null),
            "access_hash": channel.get("access_hash").cloned().unwrap_or(Value::Null),
        })
    } else {
        channel.clone()
    };
    let dialog = resolve_peer(engine, &channel_owned)?;
    if dialog.kind != "channel" {
        return Err(RpcError::bad_request_detail(
            "CHANNEL_INVALID",
            "dialog is not a channel",
        ));
    }
    let top = top_message(engine, &dialog.chat_id);
    let now = now_sec();
    let mut users: Vec<Value> = Vec::new();
    let mut chats: Vec<Value> = Vec::new();
    if let Some(chat) = chat_object_for_dialog(&dialog) {
        chats.push(chat);
    }
    users.push(self_user_object(engine, now));
    Ok(json!({
        "_": "messages.chatFull",
        "full_chat": channel_full_object(&dialog, top.as_ref().map(|m| m.id.as_str())),
        "chats": chats,
        "users": users,
    }))
}

/// messages.getFullChat: params {chat_id}. Result is TL
/// messages.chatFull with a chatFull full_chat (basic groups;
/// appProfileManager.getChatFull asks this for non-channel chats).
/// Non-group dialogs are rejected with CHAT_ID_INVALID.
pub fn messages_get_full_chat(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let chat_id = params
        .get("chat_id")
        .and_then(parse_i64_value)
        .ok_or_else(|| RpcError::bad_request_detail("CHAT_ID_INVALID", "missing chat_id"))?;
    // Strict resolve_peer takes inputPeerChat (not the output peerChat).
    let peer = json!({"_": "inputPeerChat", "chat_id": chat_id});
    let dialog = resolve_peer(engine, &peer)?;
    if dialog.kind != "group" {
        return Err(RpcError::bad_request_detail(
            "CHAT_ID_INVALID",
            "dialog is not a basic group",
        ));
    }
    let now = now_sec();
    let mut chats: Vec<Value> = Vec::new();
    if let Some(chat) = chat_object_for_dialog(&dialog) {
        chats.push(chat);
    }
    Ok(json!({
        "_": "messages.chatFull",
        "full_chat": chat_full_object(&dialog),
        "chats": chats,
        "users": [self_user_object(engine, now)],
    }))
}

/// messages.getPeerSettings: params {peer}. Result is TL
/// messages.peerSettings (webk/src/layer.d.ts:11865: settings, chats,
/// users). Settings are the empty peerSettings object; chats/users
/// carry the resolved peer's TL objects (appProfileManager.
/// getPeerSettings saves both arrays). Traced in the open path:
/// ChatBubbles.setPeer asks acknowledged getPeerSettings for the
/// sender-settings bar (bubbles.ts peerSettingsPromise); only the
/// synchronous-cached answer is awaited there, but the full result
/// must still resolve validly for the bar to render on later opens.
pub fn messages_get_peer_settings(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let dialog = resolve_peer(engine, peer)?;
    let now = now_sec();
    let mut users: Vec<Value> = Vec::new();
    let mut chats: Vec<Value> = Vec::new();
    if dialog.kind == "user" {
        users.push(user_object_for_dialog(&dialog, now));
    } else if let Some(chat) = chat_object_for_dialog(&dialog) {
        chats.push(chat);
    }
    users.push(self_user_object(engine, now));
    Ok(json!({
        "_": "messages.peerSettings",
        "settings": peer_settings_object(),
        "chats": chats,
        "users": users,
    }))
}

/// Standard base64 (RFC 4648) encoder for upload.getFile.bytes. Kept local
/// so no new dependency enters Cargo.toml: Tauri args are JSON, so the shim
/// carries byte fields as {__b64: "..."} and decodes to Uint8Array on the JS
/// side (CONNECTOR-SEAM.md section 10.3).
fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | bytes[i + 2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push_str("==");
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

/// Read an id field that Web K may send as a JSON number or decimal string
/// (TL longs travel as strings, CONNECTOR-SEAM.md section 10.3).
fn id_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(parse_i64_value).or_else(|| {
        value
            .and_then(Value::as_str)
            .and_then(|text| text.trim().parse::<i64>().ok())
    })
}

/// upload.getFile: params {location, offset, limit}. The location is the
/// fake reference Web K mints from photo.id / document.id; our minted ids are
/// TDLib local file ids, so volume_id is the primary field and id is its
/// Web-K-emitted alias (both carry the same value). offset/limit are clamped
/// to a non-negative offset and a 1..=1 MiB part: Web K requests 512 KiB
/// parts, and clamping (rather than erroring) keeps oversized or empty parts
/// harmless. Result is TL upload.file; bytes are {__b64} encoded for the
/// tl_invoke JSON boundary (the shim decodes them back to Uint8Array).
pub fn upload_get_file(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let location = params
        .get("location")
        .and_then(Value::as_object)
        .ok_or_else(|| RpcError::bad_request_detail("LOCATION_INVALID", "missing location"))?;
    let file_id = id_i64(location.get("volume_id"))
        .or_else(|| id_i64(location.get("id")))
        .or_else(|| id_i64(location.get("local_id")))
        .ok_or_else(|| {
            RpcError::bad_request_detail("LOCATION_INVALID", "missing volume_id in location")
        })?;
    let offset = id_i64(params.get("offset"))
        .ok_or_else(|| RpcError::bad_request_detail("INVALID_PARAMS", "missing offset"))?;
    if offset < 0 {
        return Err(RpcError::bad_request_detail(
            "INVALID_PARAMS",
            "offset must be non-negative",
        ));
    }
    let raw_limit = id_i64(params.get("limit"))
        .ok_or_else(|| RpcError::bad_request_detail("INVALID_PARAMS", "missing limit"))?;
    let limit = raw_limit.clamp(1, 1024 * 1024);
    let slice = engine
        .file_slice(file_id, offset, limit)
        .map_err(|err| map_engine_error(err, Some("LOCATION_INVALID")))?;
    // upload.file has no size field in layer.d.ts (only upload.webFile does);
    // Web K takes the size from the request's DownloadOptions, not the reply.
    Ok(json!({
        "_": "upload.file",
        "type": {"_": "storage.fileUnknown"},
        "mtime": now_sec(),
        "bytes": {"__b64": b64_encode(&slice.bytes)},
    }))
}
