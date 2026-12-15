//! Shared TL object builders: deterministic peer/message ids and the
//! user / chat / peer / message / dialog JSON shapes Web K reads
//! (webk/src/layer.d.ts). Every builder here sets pFlags to an object
//! (possibly empty) because the TL deserializer always produces one and
//! Web K code assigns into message.pFlags / user.pFlags directly.
//!
//! Byte fields (SRP salts etc., see handlers::account_get_password) are
//! emitted as JSON arrays of numbers 0..=255. The C3 shim converts those
//! arrays in byte-typed fields to Uint8Array, matching what the real TL
//! deserializer hands Web K. Long ids are emitted as JSON numbers; all
//! minted ids stay below 2^31 so they are exact in JS.

use crate::engine::{Engine, SPIKE_CHAT_ID};
use crate::types::{DialogSummary, Message as EngineMessage};
use serde_json::{Map, Value, json};

/// FNV-1a 64-bit over the key bytes. Stable across runs and processes:
/// no RandomState, no per-process seed.
pub fn fnv1a64(key: &str) -> u64 {
    let mut hash: u64 = 14695981039346656037;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

/// Map any key to a deterministic positive id in
/// [1_000_000_007, 2_000_000_006]. Collision risk: ~1e9 buckets, so by the
/// birthday bound collisions become likely around ~37k distinct keys and
/// certain well before a million. That is acceptable for the 12-dialog
/// mock; a real TDLib engine must supply real int64 ids instead (and emit
/// them as strings per CONNECTOR-SEAM.md section 10.3). Reverse lookups
/// resolve the first match, so a collision degrades to the wrong dialog
/// rather than an error: another reason this mapping is mock-only.
pub fn stable_id(key: &str) -> i64 {
    1_000_000_007 + (fnv1a64(key) % 1_000_000_000) as i64
}

pub fn user_id_for_chat(chat_id: &str) -> i64 {
    stable_id(&format!("user:{chat_id}"))
}

pub fn channel_id_for_chat(chat_id: &str) -> i64 {
    stable_id(&format!("channel:{chat_id}"))
}

pub fn basic_chat_id_for_chat(chat_id: &str) -> i64 {
    stable_id(&format!("chat:{chat_id}"))
}

pub fn self_user_id() -> i64 {
    stable_id("user:self")
}

pub fn author_user_id(display_name: &str) -> i64 {
    stable_id(&format!("author:{display_name}"))
}

fn access_hash_for(kind_segment: &str, key: &str) -> i64 {
    stable_id(&format!("access:{kind_segment}:{key}"))
}

/// The access_hash builders mint for a dialog of `kind` ("user" /
/// "channel"; anything else maps to the basic-chat segment). The strict
/// peer resolver requires user/channel access_hash params to equal this.
pub fn minted_access_hash(kind: &str, chat_id: &str) -> i64 {
    access_hash_for(kind_segment(kind), chat_id)
}

/// Synthetic dialog for inputUserSelf/inputPeerSelf (layer.d.ts:70/:24).
/// chat_id "self" is deliberate: user_id_for_chat("self") hashes
/// "user:self", i.e. self_user_id(), and the minted access hash matches
/// self_user_object. The mock engine has no self chat history, so engine
/// loads against it fail honestly downstream.
pub fn self_dialog_summary() -> DialogSummary {
    DialogSummary {
        chat_id: "self".to_string(),
        title: "Spike Account".to_string(),
        kind: "user".to_string(),
        hue: 0,
        last_text: String::new(),
        last_at: 0,
        last_from_me: false,
        last_read: true,
        unread: 0,
        pinned: false,
        muted: false,
        archived: false,
        online: false,
    }
}

fn kind_segment(kind: &str) -> &str {
    match kind {
        "user" => "user",
        "channel" => "channel",
        _ => "chat",
    }
}

/// Output peer ({_: peerUser|peerChat|peerChannel}) for a dialog.
pub fn peer_object_for_dialog(dialog: &DialogSummary) -> Value {
    match dialog.kind.as_str() {
        "user" => json!({"_": "peerUser", "user_id": user_id_for_chat(&dialog.chat_id)}),
        "channel" => {
            json!({"_": "peerChannel", "channel_id": channel_id_for_chat(&dialog.chat_id)})
        }
        _ => json!({"_": "peerChat", "chat_id": basic_chat_id_for_chat(&dialog.chat_id)}),
    }
}

/// Input peer (inputPeerUser|inputPeerChat|inputPeerChannel) for a dialog,
/// with the deterministic minted access_hash (Web K echoes it back in
/// params; the strict resolver requires it back verbatim, see resolve_peer).
pub fn input_peer_for_dialog(dialog: &DialogSummary) -> Value {
    let access_hash = access_hash_for(kind_segment(&dialog.kind), &dialog.chat_id);
    match dialog.kind.as_str() {
        "user" => json!({
            "_": "inputPeerUser",
            "user_id": user_id_for_chat(&dialog.chat_id),
            "access_hash": access_hash,
        }),
        "channel" => json!({
            "_": "inputPeerChannel",
            "channel_id": channel_id_for_chat(&dialog.chat_id),
            "access_hash": access_hash,
        }),
        _ => json!({
            "_": "inputPeerChat",
            "chat_id": basic_chat_id_for_chat(&dialog.chat_id),
        }),
    }
}

fn split_name(title: &str) -> (String, String) {
    match title.split_once(' ') {
        Some((first, rest)) => (first.to_string(), rest.trim().to_string()),
        None => (title.to_string(), String::new()),
    }
}

fn status_object(online: bool, last_at_ms: i64, now_sec: i64) -> Value {
    if online {
        json!({"_": "userStatusOnline", "expires": now_sec + 300})
    } else {
        json!({"_": "userStatusOffline", "was_online": (last_at_ms / 1000).max(0)})
    }
}

fn user_object(id: i64, access_key: &str, title: &str, p_flags: Value, status: Value) -> Value {
    let (first_name, last_name) = split_name(title);
    let mut object = Map::new();
    object.insert("_".to_string(), json!("user"));
    object.insert("pFlags".to_string(), p_flags);
    object.insert("id".to_string(), json!(id));
    object.insert(
        "access_hash".to_string(),
        json!(access_hash_for("user", access_key)),
    );
    object.insert("first_name".to_string(), json!(first_name));
    if !last_name.is_empty() {
        object.insert("last_name".to_string(), json!(last_name));
    }
    object.insert("photo".to_string(), json!({"_": "userProfilePhotoEmpty"}));
    object.insert("status".to_string(), status);
    Value::Object(object)
}

/// The signed-in self user ({_: user, pFlags.self}) from accounts_list.
/// Phone is omitted: the engine only exposes a masked form.
pub fn self_user_object(engine: &dyn Engine, _now_sec: i64) -> Value {
    let (title, _) = engine
        .accounts_list()
        .ok()
        .and_then(|mut accounts| accounts.drain(..).next())
        .map(|account| (account.display_name.clone(), account.phone_masked.clone()))
        .unwrap_or_else(|| ("Spike Account".to_string(), None));
    user_object(
        self_user_id(),
        "self",
        &title,
        json!({"self": true, "contact": true}),
        json!({"_": "userStatusEmpty"}),
    )
}

/// User object for a kind "user" dialog (the peer is the user).
pub fn user_object_for_dialog(dialog: &DialogSummary, now_sec: i64) -> Value {
    user_object(
        user_id_for_chat(&dialog.chat_id),
        &dialog.chat_id,
        &dialog.title,
        json!({"contact": true}),
        status_object(dialog.online, dialog.last_at, now_sec),
    )
}

/// User object for a message author known only by display name (group
/// members in the mock are names, not dialogs). Ids are name hashes, so
/// the same name in different chats maps to the same user id here even
/// though the engine has no real member registry.
pub fn user_object_for_author(display_name: &str) -> Value {
    user_object(
        author_user_id(display_name),
        display_name,
        display_name,
        json!({}),
        json!({"_": "userStatusRecently", "pFlags": {}}),
    )
}

/// Chat object for group/channel dialogs; None for user dialogs (those
/// are users, not chats). participants_count and date are placeholders:
/// the engine stores neither a member count nor a creation date, so both
/// derive from the dialog summary (0 members, last-activity date).
pub fn chat_object_for_dialog(dialog: &DialogSummary) -> Option<Value> {
    let date_sec = (dialog.last_at / 1000).max(0);
    match dialog.kind.as_str() {
        "group" => Some(json!({
            "_": "chat",
            "pFlags": {},
            "id": basic_chat_id_for_chat(&dialog.chat_id),
            "title": dialog.title,
            "photo": {"_": "chatPhotoEmpty"},
            "participants_count": 0,
            "date": date_sec,
            "version": 1,
        })),
        "channel" => Some(json!({
            "_": "channel",
            "pFlags": {"broadcast": true, "creator": true},
            "id": channel_id_for_chat(&dialog.chat_id),
            "access_hash": access_hash_for("channel", &dialog.chat_id),
            "title": dialog.title,
            "photo": {"_": "chatPhotoEmpty"},
            "date": date_sec,
            "participants_count": 0,
        })),
        _ => None,
    }
}

pub fn notify_settings_for_dialog(dialog: &DialogSummary) -> Value {
    json!({
        "_": "peerNotifySettings",
        "show_previews": true,
        "silent": false,
        "mute_until": if dialog.muted { 2147483647 } else { 0 },
    })
}

/// Locally sent messages live above this id (engine ids m-local-<k>).
/// Keeps them clear of generated ids (1..=10000 in the mock).
pub const LOCAL_MESSAGE_ID_BASE: i64 = 1_500_000_000;

/// Trailing generated index of an engine message id, if any:
/// "m-<n>" (spike chat) or "<chat>-m-<n>" (other chats).
fn generated_index(engine_id: &str) -> Option<i64> {
    if let Some(rest) = engine_id.strip_prefix("m-") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return rest.parse::<i64>().ok();
        }
    }
    let idx = engine_id.rfind("-m-")?;
    let rest = &engine_id[idx + 3..];
    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
        rest.parse::<i64>().ok()
    } else {
        None
    }
}

/// TL message id (int) for an engine message id in a given chat.
/// Generated rows reuse their index n (per-chat scope: Web K keys
/// messages by peer + id, and channels by channel id + id). Sent rows
/// map to LOCAL_MESSAGE_ID_BASE + k. Anything else falls back to a
/// name hash in [1000, 900999]; that fallback is not reversible, so
/// offset_id paging against such a message fails with
/// MESSAGE_ID_INVALID instead of silently paging wrong (documented
/// batch-1 limit; the mock only produces the reversible shapes above).
pub fn tl_message_id_str(chat_id: &str, engine_id: &str) -> i64 {
    if let Some(rest) = engine_id.strip_prefix("m-local-") {
        if let Ok(k) = rest.parse::<i64>() {
            return LOCAL_MESSAGE_ID_BASE + k;
        }
    }
    if let Some(n) = generated_index(engine_id) {
        return if n > 0 { n } else { 1 };
    }
    1000 + (stable_id(&format!("message:{chat_id}:{engine_id}")) % 900_000)
}

pub fn tl_message_id(message: &EngineMessage) -> i64 {
    tl_message_id_str(&message.chat_id, &message.id)
}

/// Reverse of tl_message_id_str for the reversible shapes.
pub fn engine_message_id_for_tl(chat_id: &str, tl_id: i64) -> String {
    if tl_id >= LOCAL_MESSAGE_ID_BASE {
        format!("m-local-{}", tl_id - LOCAL_MESSAGE_ID_BASE)
    } else if chat_id == SPIKE_CHAT_ID {
        format!("m-{tl_id}")
    } else {
        format!("{chat_id}-m-{tl_id}")
    }
}

fn media_id_for(message: &EngineMessage) -> i64 {
    let label = message
        .media
        .label
        .as_deref()
        .unwrap_or(&message.media.kind);
    stable_id(&format!(
        "media:{}:{}:{}",
        message.chat_id, message.id, label
    ))
}

/// TL media for an engine media row.
///
/// When the media carries a real TDLib file id, emit a downloadable TL photo
/// or document: the id is the TDLib local file id, which doubles as the
/// fake reference volume_id upload.getFile reads. When there is no file id
/// (MockEngine, which carries only kind + label), keep the historical
/// photoEmpty/documentEmpty shapes byte-identical.
fn media_object_for(message: &EngineMessage) -> Option<Value> {
    if let Some(file_id) = message.media.file_id {
        let file_size = message.media.file_size.unwrap_or(0);
        // The fake file_reference is empty: TDLib has no file_reference.
        // Web K still builds its InputFileLocation from photo.id / doc.id.
        let fake_location = json!({
            "_": "inputFileLocation",
            "volume_id": file_id,
            "local_id": 0,
            "secret": 0,
            "file_reference": [],
        });
        return match message.media.kind.as_str() {
            "photo" => Some(json!({
                "_": "messageMediaPhoto",
                "pFlags": {},
                "photo": {
                    "_": "photo",
                    "pFlags": {},
                    "id": file_id,
                    "access_hash": 0,
                    "file_reference": [],
                    "date": 0,
                    "dc_id": 0,
                    "sizes": [{
                        "_": "photoSize",
                        "type": "s",
                        "w": 0,
                        "h": 0,
                        "size": file_size,
                        "location": fake_location,
                    }],
                },
            })),
            "video" | "voice" | "file" => {
                let p_flags = if message.media.kind == "voice" {
                    json!({"voice": true})
                } else {
                    json!({})
                };
                Some(json!({
                    "_": "messageMediaDocument",
                    "pFlags": p_flags,
                    "document": {
                        "_": "document",
                        "pFlags": {},
                        "id": file_id,
                        "access_hash": 0,
                        "file_reference": [],
                        "date": 0,
                        "dc_id": 0,
                        "file_name": message.media.label.as_deref().unwrap_or(""),
                        "mime_type": "",
                        "size": file_size,
                        "thumbs": [],
                        "thumb": Value::Null,
                        "attributes": [],
                    },
                }))
            }
            _ => Some(json!({"_": "messageMediaUnsupported"})),
        };
    }
    match message.media.kind.as_str() {
        "none" => None,
        "photo" => Some(json!({
            "_": "messageMediaPhoto",
            "pFlags": {},
            "photo": {"_": "photoEmpty", "id": media_id_for(message)},
        })),
        "video" | "voice" | "file" => {
            let p_flags = if message.media.kind == "voice" {
                json!({"voice": true})
            } else {
                json!({})
            };
            Some(json!({
                "_": "messageMediaDocument",
                "pFlags": p_flags,
                "document": {"_": "documentEmpty", "id": media_id_for(message)},
            }))
        }
        _ => Some(json!({"_": "messageMediaUnsupported"})),
    }
}

fn reactions_object_for(message: &EngineMessage) -> Option<Value> {
    if message.reactions.is_empty() {
        return None;
    }
    let results: Vec<Value> = message
        .reactions
        .iter()
        .map(|reaction| {
            let mut entry = Map::new();
            entry.insert("_".to_string(), json!("reactionCount"));
            entry.insert(
                "reaction".to_string(),
                json!({"_": "reactionEmoji", "emoticon": reaction.emoji}),
            );
            entry.insert("count".to_string(), json!(reaction.count));
            if reaction.mine {
                entry.insert("chosen_order".to_string(), json!(0));
            }
            Value::Object(entry)
        })
        .collect();
    Some(json!({
        "_": "messageReactions",
        "pFlags": {},
        "results": results,
    }))
}

fn author_peer_for(message: &EngineMessage, dialog: Option<&DialogSummary>) -> Value {
    if message.from_me {
        return json!({"_": "peerUser", "user_id": self_user_id()});
    }
    if let Some(dialog) = dialog {
        if dialog.kind == "user" && message.author == dialog.title {
            return json!({"_": "peerUser", "user_id": user_id_for_chat(&dialog.chat_id)});
        }
    }
    json!({"_": "peerUser", "user_id": author_user_id(&message.author)})
}

/// User object for a message author in context (self / dialog peer /
/// hashed display name). Used to fill users[] envelopes.
pub fn author_user_object_for(
    engine: &dyn Engine,
    message: &EngineMessage,
    dialog: Option<&DialogSummary>,
    now_sec: i64,
) -> Value {
    if message.from_me {
        return self_user_object(engine, now_sec);
    }
    if let Some(dialog) = dialog {
        if dialog.kind == "user" && message.author == dialog.title {
            return user_object_for_dialog(dialog, now_sec);
        }
    }
    user_object_for_author(&message.author)
}

fn peer_object_for_message(message: &EngineMessage, dialog: Option<&DialogSummary>) -> Value {
    match dialog {
        Some(dialog) => peer_object_for_dialog(dialog),
        None => json!({
            "_": "peerChat",
            "chat_id": basic_chat_id_for_chat(&message.chat_id),
        }),
    }
}

/// TL {_: message} for an engine message. edit_date mirrors date when
/// edited (the engine stores no edit timestamp).
pub fn message_object(message: &EngineMessage, dialog: Option<&DialogSummary>) -> Value {
    let date_sec = (message.at / 1000).max(0);
    let mut p_flags = Map::new();
    if message.from_me {
        p_flags.insert("out".to_string(), json!(true));
    }
    if let Some(dialog) = dialog {
        if dialog.kind == "channel" {
            p_flags.insert("post".to_string(), json!(true));
        }
    }
    let mut object = Map::new();
    object.insert("_".to_string(), json!("message"));
    object.insert("pFlags".to_string(), Value::Object(p_flags));
    object.insert("id".to_string(), json!(tl_message_id(message)));
    object.insert("from_id".to_string(), author_peer_for(message, dialog));
    object.insert(
        "peer_id".to_string(),
        peer_object_for_message(message, dialog),
    );
    if let Some(reply_to_id) = &message.reply_to_id {
        object.insert(
            "reply_to".to_string(),
            json!({
                "_": "messageReplyHeader",
                "reply_to_msg_id": tl_message_id_str(&message.chat_id, reply_to_id),
            }),
        );
    }
    object.insert("date".to_string(), json!(date_sec));
    object.insert("message".to_string(), json!(message.text));
    if message.edited {
        object.insert("edit_date".to_string(), json!(date_sec));
    }
    if let Some(media) = media_object_for(message) {
        object.insert("media".to_string(), media);
    }
    if let Some(reactions) = reactions_object_for(message) {
        object.insert("reactions".to_string(), reactions);
    }
    Value::Object(object)
}

/// TL {_: dialog} for a dialog summary plus its top engine message id.
/// read_inbox_max_id / read_outbox_max_id are approximations from the
/// summary flags (engine stores last_read / last_from_me only).
pub fn dialog_object(dialog: &DialogSummary, top_engine_message_id: Option<&str>) -> Value {
    let top_message = top_engine_message_id
        .map(|id| tl_message_id_str(&dialog.chat_id, id))
        .unwrap_or(0);
    let mut p_flags = Map::new();
    if dialog.pinned {
        p_flags.insert("pinned".to_string(), json!(true));
    }
    let mut object = Map::new();
    object.insert("_".to_string(), json!("dialog"));
    object.insert("pFlags".to_string(), Value::Object(p_flags));
    object.insert("peer".to_string(), peer_object_for_dialog(dialog));
    object.insert("top_message".to_string(), json!(top_message));
    object.insert(
        "read_inbox_max_id".to_string(),
        json!(if dialog.last_read { top_message } else { 0 }),
    );
    object.insert(
        "read_outbox_max_id".to_string(),
        json!(if dialog.last_from_me { top_message } else { 0 }),
    );
    object.insert("unread_count".to_string(), json!(dialog.unread));
    object.insert("unread_mentions_count".to_string(), json!(0));
    object.insert("unread_reactions_count".to_string(), json!(0));
    object.insert("unread_poll_votes_count".to_string(), json!(0));
    object.insert(
        "notify_settings".to_string(),
        notify_settings_for_dialog(dialog),
    );
    if dialog.archived {
        object.insert("folder_id".to_string(), json!(1));
    }
    Value::Object(object)
}

/// Parse a JSON long STRICTLY integral-only (forge spec): a JSON integer
/// that fits i64 (as_i64, or as_u64 <= i64::MAX). Floats (even 5.0),
/// strings, and out-of-range integers are rejected (None) so callers map
/// them to 400 instead of silently truncating/parsing a foreign shape.
/// Minted ids are < 2^31, so Web K sends them as exact JSON numbers.
pub fn parse_i64_value(value: &Value) -> Option<i64> {
    match value {
        // is_f64 guard first: a float representation (5.0) is rejected
        // even when its value is integral.
        Value::Number(number) if !number.is_f64() => number.as_i64().or_else(|| {
            number
                .as_u64()
                .and_then(|u| if u <= i64::MAX as u64 { Some(u as i64) } else { None })
        }),
        _ => None,
    }
}

pub fn all_dialogs(engine: &dyn Engine) -> Result<Vec<DialogSummary>, super::RpcError> {
    engine
        .dialogs_load("all")
        .map_err(|err| super::map_engine_error(err, Some("INVALID_PARAMS")))
}

fn peer_invalid(detail: impl std::fmt::Display) -> super::RpcError {
    super::RpcError::bad_request_detail("PEER_ID_INVALID", detail)
}

/// Required integral id/access_hash field of a strict peer object.
fn req_peer_integral(map: &Map<String, Value>, key: &str) -> Result<i64, super::RpcError> {
    let value = map
        .get(key)
        .ok_or_else(|| peer_invalid(format!("peer object carries no {key}")))?;
    parse_i64_value(value).ok_or_else(|| peer_invalid(format!("{key} is not an integer")))
}

fn find_peer_dialog(
    dialogs: &[DialogSummary],
    numeric_id: i64,
    kind: &str,
) -> Result<DialogSummary, super::RpcError> {
    let found = dialogs.iter().find(|dialog| {
        dialog.kind == kind
            && match kind {
                "user" => user_id_for_chat(&dialog.chat_id) == numeric_id,
                "channel" => channel_id_for_chat(&dialog.chat_id) == numeric_id,
                _ => basic_chat_id_for_chat(&dialog.chat_id) == numeric_id,
            }
    });
    found
        .cloned()
        .ok_or_else(|| peer_invalid(format!("unknown peer id {numeric_id}")))
}

/// inputPeerUser/inputPeerChannel must echo the builders-minted hash.
fn check_peer_access_hash(map: &Map<String, Value>, dialog: &DialogSummary) -> Result<(), super::RpcError> {
    let given = req_peer_integral(map, "access_hash")?;
    if given != minted_access_hash(&dialog.kind, &dialog.chat_id) {
        return Err(peer_invalid("access_hash mismatch"));
    }
    Ok(())
}

/// Resolve a TL peer param to the engine dialog. STRICT (forge spec):
/// the peer must be an object whose "_" is inputPeerUser (user_id +
/// minted access_hash), inputPeerChat (chat_id), inputPeerChannel
/// (channel_id + minted access_hash), or a self tag (inputUserSelf per
/// spec, plus inputPeerSelf, the actual InputPeer self tag at
/// layer.d.ts:24; both resolve to self_dialog_summary()). Ids and
/// access hashes must be integral i64 (parse_i64_value). A bare
/// string/number, any other tag (output peers peerUser/peerChat/
/// peerChannel, inputUser/inputChannel, FromMessage wrappers,
/// inputPeerEmpty), a missing/non-integral field, or a mismatched
/// access_hash is 400 PEER_ID_INVALID. Callers whose TL params carry a
/// different input type (channels.getFullChannel's InputChannel) must
/// translate to the inputPeer shape before calling this.
pub fn resolve_peer(engine: &dyn Engine, peer: &Value) -> Result<DialogSummary, super::RpcError> {
    let dialogs = all_dialogs(engine)?;
    resolve_peer_with_dialogs(&dialogs, peer)
}

pub fn resolve_peer_with_dialogs(
    dialogs: &[DialogSummary],
    peer: &Value,
) -> Result<DialogSummary, super::RpcError> {
    let Value::Object(map) = peer else {
        return Err(peer_invalid("peer must be an object"));
    };
    let Some(tag) = map.get("_").and_then(Value::as_str) else {
        return Err(peer_invalid("peer object carries no _ tag"));
    };
    match tag {
        "inputPeerUser" => {
            let numeric_id = req_peer_integral(map, "user_id")?;
            let dialog = find_peer_dialog(dialogs, numeric_id, "user")?;
            check_peer_access_hash(map, &dialog)?;
            Ok(dialog)
        }
        "inputPeerChannel" => {
            let numeric_id = req_peer_integral(map, "channel_id")?;
            let dialog = find_peer_dialog(dialogs, numeric_id, "channel")?;
            check_peer_access_hash(map, &dialog)?;
            Ok(dialog)
        }
        "inputPeerChat" => {
            let numeric_id = req_peer_integral(map, "chat_id")?;
            find_peer_dialog(dialogs, numeric_id, "group")
        }
        "inputUserSelf" | "inputPeerSelf" => Ok(self_dialog_summary()),
        other => Err(peer_invalid(format!("unsupported peer tag {other}"))),
    }
}

/// Resolve one users.getUsers entry (InputUser / numeric id) to a TL user
/// object. Unknown ids become {_: userEmpty, id} (honest: the engine has
/// no such user) rather than a fabricated full user.
pub fn user_object_for_input_user(
    engine: &dyn Engine,
    input: &Value,
    now_sec: i64,
) -> Result<Value, super::RpcError> {
    let tag = input.get("_").and_then(Value::as_str).unwrap_or("");
    if tag == "inputUserSelf" || tag == "inputPeerSelf" {
        return Ok(self_user_object(engine, now_sec));
    }
    let numeric_id: Option<i64> = match input {
        Value::Object(_) => input
            .get("user_id")
            .or_else(|| input.get("id"))
            .and_then(parse_i64_value),
        _ => parse_i64_value(input),
    };
    let Some(numeric_id) = numeric_id else {
        return Err(super::RpcError::bad_request_detail(
            "USER_ID_INVALID",
            "user entry carries no id",
        ));
    };
    if numeric_id == self_user_id() {
        return Ok(self_user_object(engine, now_sec));
    }
    let dialogs = all_dialogs(engine)?;
    if let Some(dialog) = dialogs
        .iter()
        .find(|d| d.kind == "user" && user_id_for_chat(&d.chat_id) == numeric_id)
    {
        return Ok(user_object_for_dialog(dialog, now_sec));
    }
    Ok(json!({"_": "userEmpty", "id": numeric_id}))
}

/// TL {_: peerSettings} (webk/src/layer.d.ts:2391): pFlags present and
/// empty = no report/block/autoarchive flags. Required by
/// messages.getPeerSettings (res MessagesPeerSettings) and embedded in
/// userFull.settings.
pub fn peer_settings_object() -> Value {
    json!({"_": "peerSettings", "pFlags": {}})
}

/// TL {_: peerNotifySettings} with mute_until 0 (unmuted). Used where no
/// dialog summary is at hand (full-user/full-chat builders).
pub fn default_notify_settings_object() -> Value {
    json!({
        "_": "peerNotifySettings",
        "show_previews": true,
        "silent": false,
        "mute_until": 0,
    })
}

/// TL {_: userFull} (webk/src/layer.d.ts:2509) wrapping the given TL user
/// object: required fields are settings, notify_settings and
/// common_chats_count. The engine stores no profile extras (about,
/// pinned, ttl...), so they stay absent (all optional in the layer).
pub fn user_full_object(user: &Value) -> Value {
    let id = user.get("id").cloned().unwrap_or(Value::from(0));
    json!({
        "_": "userFull",
        "pFlags": {},
        "id": id,
        "settings": peer_settings_object(),
        "notify_settings": default_notify_settings_object(),
        "common_chats_count": 0,
    })
}

/// TL {_: channelFull} (webk/src/layer.d.ts:876) for a channel dialog:
/// required read_inbox/outbox_max_id, unread_count, chat_photo,
/// notify_settings, bot_info and pts. Participant counters are absent
/// (optional) except participants_count, pinned to 0: the engine stores
/// no member count (same placeholder as chat_object_for_dialog).
pub fn channel_full_object(dialog: &DialogSummary, top_engine_message_id: Option<&str>) -> Value {
    let top_id = top_engine_message_id
        .map(|id| tl_message_id_str(&dialog.chat_id, id))
        .unwrap_or(0);
    json!({
        "_": "channelFull",
        "pFlags": {},
        "id": channel_id_for_chat(&dialog.chat_id),
        "about": "",
        "participants_count": 0,
        "read_inbox_max_id": if dialog.last_read { top_id } else { 0 },
        "read_outbox_max_id": if dialog.last_from_me { top_id } else { 0 },
        "unread_count": dialog.unread,
        "chat_photo": {"_": "photoEmpty", "id": 0},
        "notify_settings": notify_settings_for_dialog(dialog),
        "bot_info": [],
        "pts": 1,
    })
}

/// TL {_: chatFull} (webk/src/layer.d.ts:853) for a basic-group dialog:
/// required id, about, participants and notify_settings. Participants
/// use chatParticipantsForbidden with the self participant
/// (chatParticipant requires user_id/inviter_id/date, layer.d.ts:960):
/// the engine has no member registry for basic groups in the mock.
pub fn chat_full_object(dialog: &DialogSummary) -> Value {
    let self_id = self_user_id();
    let date_sec = (dialog.last_at / 1000).max(0);
    json!({
        "_": "chatFull",
        "pFlags": {},
        "id": basic_chat_id_for_chat(&dialog.chat_id),
        "about": "",
        "participants": {
            "_": "chatParticipantsForbidden",
            "chat_id": basic_chat_id_for_chat(&dialog.chat_id),
            "self_participant": {
                "_": "chatParticipant",
                "user_id": self_id,
                "inviter_id": self_id,
                "date": date_sec,
            },
        },
        "notify_settings": notify_settings_for_dialog(dialog),
    })
}
