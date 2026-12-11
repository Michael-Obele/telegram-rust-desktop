//! Batch-1 handlers: one function per REGISTRY row, translating TL params
//! to Engine calls and TL results to builders::* shapes. Field names on
//! both sides follow webk/src/layer.d.ts (snake_case TL names in params
//! and results; ids may arrive as numbers or decimal strings).

use super::builders::*;
use super::{RpcError, current_seq, map_engine_error, next_seq};
use crate::engine::Engine;
use crate::types::{AuthState, DialogSummary, Message as EngineMessage};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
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
/// Result: {_: auth.sentCode, type: {_: auth.sentCodeTypeApp, length: 5},
/// phone_code_hash, timeout, phone_number}. phone_code_hash is a
/// deterministic hash of the number; the mock signIn ignores it, but
/// round-tripping a stable string keeps Web K state handling honest.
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
    let timeout = match state {
        AuthState::WaitCode { resend_in_sec, .. } => i64::from(resend_in_sec),
        _ => {
            return Err(RpcError::bad_request_detail(
                "AUTH_NOT_READY",
                "sendCode did not reach wait_code",
            ));
        }
    };
    let phone_code_hash = format!("{:x}", fnv1a64(&phone_number));
    Ok(json!({
        "_": "auth.sentCode",
        "type": {"_": "auth.sentCodeTypeApp", "length": 5},
        "phone_code_hash": phone_code_hash,
        "timeout": timeout,
        "phone_number": phone_number,
    }))
}

/// auth.signIn: params {phone_number, phone_code_hash, phone_code}
/// (also accepts code, and email_verification.code for shape parity).
/// Engine: auth_submit("code", code), mock code "12345" -> wait_password.
/// A correct code therefore returns 401 SESSION_PASSWORD_NEEDED, the real
/// TL signal Web K AuthCodeCard catches to open the password card. If the
/// engine is already Ready after the submit, returns auth.authorization
/// with the self user. Wrong code -> 400 PHONE_CODE_INVALID.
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
        AuthState::WaitPassword => Err(RpcError::new(
            401,
            "SESSION_PASSWORD_NEEDED cloud password required after login code",
        )),
        AuthState::Ready => Ok(json!({
            "_": "auth.authorization",
            "pFlags": {},
            "user": self_user_object(engine, now_sec()),
        })),
        _ => Err(RpcError::bad_request_detail(
            "AUTH_NOT_READY",
            "signIn did not reach wait_password or ready",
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

/// account.getPassword: no params. Mock engines (engine_info.kind ==
/// "mock") return the no-password shape (see the is_mock branch);
/// other engines return {_: account.password, pFlags.has_password,
/// current_algo, srp_B, srp_id, hint, new_algo, new_secure_algo,
/// secure_random} with byte fields as JSON number arrays (C3
/// converts to Uint8Array) for the real TDLib path.
///
/// SRP reality check (webk/src/lib/crypto/srp.ts computeSRP): the JS
/// path casts current_algo to the SHA256-PBKDF2 algo, validates p/g via
/// verifyDhPrimeAndGenerator (fast path: known prime above + g in
/// {3,4,5,7}) and requires 248 <= len(srp_B) <= 256 and 0 < B < p. The
/// values below satisfy those checks (known prime, g=3, srp_B is the
/// 256-byte big-endian encoding of 2) so untouched computeSRP does not
/// throw on shape alone. srp_B is NOT g^b mod p for any password the
/// engine knows: no proof computed from it verifies against anything.
/// Mock-mode completion therefore needs the documented C3 intercept:
/// in connector mode, PasswordManager.getInputCheckPassword / check
/// (webk/src/lib/appManagers/passwordManager.ts:69-88) must skip SRP and
/// hand the entered password to Rust (the auth.checkPassword registry
/// row in the next batch wires Engine auth_submit("password", ...);
/// for the real TDLib path the same intercept sends plaintext to
/// checkAuthenticationPassword). Until C3 lands that intercept, a Web K
/// password submit computes a proof locally then fails at the
/// unimplemented auth.checkPassword (400) - a known batch-1 gap, not a
/// wrong shape. PasswordCard itself only reads hint from this result.
pub fn account_get_password(engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    // * Mock alignment (C4-open): when the engine is the spike mock
    // * (engine_info.kind == "mock"), return the no-password shape the JS
    // * browser mock uses (tauriBridge.ts account.getPassword): pFlags
    // * carries NO has_password (layer.d.ts:5513 AccountPassword:
    // * has_password is an optional pFlag), new_algo/new_secure_algo are
    // * the Unknown algos and secure_random is 32 zero bytes. Web K reads
    // * pFlags.has_password to decide whether to enter its SRP 2FA card
    // * (PasswordManager), so in spike mode it skips the card entirely.
    // * The real-shape path below is kept for a non-mock engine (the
    // * future TDLib engine, whose kind is not "mock"): it returns the
    // * full SRP parameter set Web K's computeSRP validates, documented
    // * above. If engine_info itself fails, fall through to the real
    // * shape rather than pretending there is no password.
    let is_mock = engine
        .engine_info()
        .map(|info| info.kind == "mock")
        .unwrap_or(false);
    if is_mock {
        return Ok(json!({
            "_": "account.password",
            "pFlags": {},
            "new_algo": {"_": "passwordKdfAlgoUnknown"},
            "new_secure_algo": {"_": "securePasswordKdfAlgoUnknown"},
            "secure_random": vec![0u8; 32],
        }));
    }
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
                    // inputPeerEmpty / absent peer matches any anchor.
                    if peer.get("_").and_then(Value::as_str) == Some("inputPeerEmpty") {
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
/// chat_history_load(chat, before, limit) where before derives from
/// offset_id (0 = newest page). Engine returns ascending; TL returns
/// descending, so the page is reversed. add_offset / min_id / max_id /
/// offset_date are accepted and ignored in batch 1 (documented limit;
/// Web K commonOptions sends zeros for the first page). Result:
/// messages.messages {messages, chats, users} with the peer chat/user
/// plus every distinct message author in users[].
pub fn messages_get_history(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let dialog = resolve_peer(engine, peer)?;
    let limit = opt_i64(params, &["limit"]).unwrap_or(20).clamp(1, 1000);
    let offset_id = opt_i64(params, &["offset_id"]).unwrap_or(0);
    let before_id = if offset_id != 0 {
        Some(engine_message_id_for_tl(&dialog.chat_id, offset_id))
    } else {
        None
    };
    let mut messages = engine
        .chat_history_load(&dialog.chat_id, before_id.as_deref(), limit)
        .map_err(|err| map_engine_error(err, Some("MESSAGE_ID_INVALID")))?;
    messages.reverse();
    let tl_messages: Vec<Value> = messages
        .iter()
        .map(|message| message_object(message, Some(&dialog)))
        .collect();
    let (users, chats) = collect_users_and_chats(engine, &dialog, &messages, now_sec());
    Ok(json!({
        "_": "messages.messages",
        "messages": tl_messages,
        "chats": chats,
        "users": users,
    }))
}

/// users.getUsers: params {id: [InputUser]}. Result is a bare TL array
/// of user objects (handler result type Array<User> in layer.d.ts).
/// inputUserSelf -> self; known user dialogs -> full user objects;
/// unknown numeric ids -> {_: userEmpty, id}.
pub fn users_get_users(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let ids = params
        .get("id")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::bad_request_detail("INVALID_PARAMS", "missing id array"))?;
    let now = now_sec();
    let mut out = Vec::with_capacity(ids.len());
    for input in ids {
        out.push(user_object_for_input_user(engine, input, now)?);
    }
    Ok(Value::Array(out))
}

/// messages.readHistory: params {peer, max_id}. Result:
/// messages.affectedMessages {pts, pts_count: 1} with pts from the
/// connector sequence counter. Deviation: the Engine trait has no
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
        "pts": next_seq(),
        "pts_count": 1,
    }))
}

fn sent_dedup() -> &'static Mutex<HashMap<(String, String), Value>> {
    static DEDUP: OnceLock<Mutex<HashMap<(String, String), Value>>> = OnceLock::new();
    DEDUP.get_or_init(|| Mutex::new(HashMap::new()))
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
/// Engine: message_send(chat, text, reply). Result is a TL Updates
/// envelope {_: updates, updates: [updateNewMessage |
/// updateNewChannelMessage], users, chats, date, seq} with seq (and the
/// update pts, pts_count 1) from the connector counter starting at 1.
/// random_id dedup (CONNECTOR-SEAM.md section 10.3): a repeat send with
/// the same (chat, random_id) replays the stored envelope verbatim
/// instead of sending twice. The map is process-global and unbounded,
/// which is acceptable for the mock and must be replaced by engine-side
/// idempotency for a real account. Web K processes Updates results of
/// invokeApi directly (appMessagesManager sendMessage path), and also
/// matches the optimistic bubble via the random_id echoed onto the TL
/// message object here.
pub fn messages_send_message(engine: &dyn Engine, params: &Value) -> Result<Value, RpcError> {
    let params = as_object(params)?;
    let peer = params
        .get("peer")
        .ok_or_else(|| RpcError::bad_request_detail("PEER_ID_INVALID", "missing peer"))?;
    let dialog = resolve_peer(engine, peer)?;
    let text = req_str(params, &["message"], "MESSAGE_REQUIRED")?;
    let random_id_value = params.get("random_id").cloned();
    let random_key = random_id_value.as_ref().and_then(param_string);
    if let Some(key) = &random_key {
        if let Ok(map) = sent_dedup().lock() {
            if let Some(previous) = map.get(&(dialog.chat_id.clone(), key.clone())) {
                return Ok(previous.clone());
            }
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
    let seq = next_seq();
    let mut tl_message = message_object(&sent, Some(&dialog_after));
    if let Some(random_id) = &random_id_value {
        if let Some(object) = tl_message.as_object_mut() {
            object.insert("random_id".to_string(), random_id.clone());
        }
    }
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
        "updates": [{
            "_": update_tag,
            "message": tl_message,
            "pts": seq,
            "pts_count": 1,
        }],
        "users": users,
        "chats": chats,
        "date": (sent.at / 1000).max(0),
        "seq": seq,
    });
    if let Some(key) = &random_key {
        if let Ok(mut map) = sent_dedup().lock() {
            map.insert((dialog.chat_id.clone(), key.clone()), envelope.clone());
        }
    }
    Ok(envelope)
}

/// updates.getState: no params, no error (Web K retries on error, so this
/// must never fail). Result is TL updates.state
/// (webk/src/layer.d.ts:4234: pts, qts, date, seq, unread_count - all
/// numbers): pts and seq are the current connector seq (see current_seq,
/// shared with sendMessage/readHistory), qts is 0 (no private-update
/// queue), date is now, unread_count sums the engine dialogs' unread
/// counts (0 when the engine cannot list dialogs).
pub fn updates_get_state(engine: &dyn Engine, _params: &Value) -> Result<Value, RpcError> {
    let seq = current_seq();
    let unread_count: u64 = all_dialogs(engine)
        .map(|dialogs| dialogs.iter().map(|dialog| u64::from(dialog.unread)).sum())
        .unwrap_or(0);
    Ok(json!({
        "_": "updates.state",
        "pts": seq,
        "qts": 0,
        "date": now_sec(),
        "seq": seq,
        "unread_count": unread_count,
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
    let dialog = resolve_peer(engine, channel)?;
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
    let peer = json!({"_": "peerChat", "chat_id": chat_id});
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
