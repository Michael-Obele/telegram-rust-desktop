pub mod connector;
pub mod engine;
pub mod tdlib_engine;
pub mod secrets;
pub mod types;

#[cfg(test)]
mod engine_tests;

use engine::{ACCOUNT_ID, Engine, MockEngine};
use tdlib_engine::TdlibEngine;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tauri::{Emitter, Manager};
use types::*;

/// Shared Tauri state: the engine behind its trait, plus the per-account
/// monotonic event sequence counter.
pub struct AppState {
    engine: Arc<dyn Engine>,
    seq: Arc<AtomicU64>,
}

fn next_seq(counter: &AtomicU64) -> u64 {
    counter.fetch_add(1, Ordering::SeqCst) + 1
}

fn emit_with_seq(app: &tauri::AppHandle, counter: &AtomicU64, kind: &str, data: serde_json::Value) {
    let payload = EngineEvent {
        seq: next_seq(counter),
        account_id: ACCOUNT_ID.to_string(),
        kind: kind.to_string(),
        data,
    };
    let _ = app.emit("engine-event", payload);
}

fn emit_event(app: &tauri::AppHandle, state: &AppState, kind: &str, data: serde_json::Value) {
    emit_with_seq(app, &state.seq, kind, data);
}

fn to_value<T: serde::Serialize>(value: T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

fn emit_auth(app: &tauri::AppHandle, state: &AppState, auth: &AuthState) {
    emit_event(app, state, "auth_state", to_value(auth.clone()));
}

fn emit_unread(app: &tauri::AppHandle, state: &AppState) {
    if let Ok(total) = state.engine.unread_total() {
        emit_event(
            app,
            state,
            "unread_totals",
            to_value(UnreadTotals { total }),
        );
    }
}

fn emit_dialog(app: &tauri::AppHandle, state: &AppState, chat_id: &str) {
    if let Ok(Some(dialog)) = state.engine.dialog_get(chat_id) {
        emit_event(app, state, "dialog_upsert", to_value(dialog));
    }
}

#[tauri::command]
fn engine_info(state: tauri::State<'_, AppState>) -> EngineResult<EngineInfo> {
    state.engine.engine_info()
}

#[tauri::command]
fn credentials_set(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    api_id: String,
    api_hash: String,
) -> EngineResult<CredentialsResponse> {
    let result = state.engine.credentials_set(&api_id, &api_hash)?;
    if let Ok(auth) = state.engine.auth_state_get() {
        emit_auth(&app, &state, &auth);
    }
    Ok(result)
}

#[tauri::command]
fn auth_state_get(state: tauri::State<'_, AppState>) -> EngineResult<AuthState> {
    state.engine.auth_state_get()
}

#[tauri::command]
fn auth_submit(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    field: String,
    value: String,
) -> EngineResult<AuthState> {
    let result = state.engine.auth_submit(&field, &value)?;
    emit_auth(&app, &state, &result);
    if result == AuthState::Ready {
        emit_event(
            &app,
            &state,
            "connection",
            to_value(ConnectionState { online: true }),
        );
    }
    Ok(result)
}

#[tauri::command]
fn accounts_list(state: tauri::State<'_, AppState>) -> EngineResult<Vec<AccountSummary>> {
    state.engine.accounts_list()
}

#[tauri::command]
fn accounts_logout(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> EngineResult<LogoutResponse> {
    let result = state.engine.accounts_logout()?;
    if let Ok(auth) = state.engine.auth_state_get() {
        emit_auth(&app, &state, &auth);
    }
    emit_unread(&app, &state);
    emit_event(
        &app,
        &state,
        "connection",
        to_value(ConnectionState { online: false }),
    );
    Ok(result)
}

#[tauri::command]
fn dialogs_load(
    state: tauri::State<'_, AppState>,
    folder: String,
) -> EngineResult<Vec<DialogSummary>> {
    state.engine.dialogs_load(&folder)
}

#[tauri::command]
fn chat_history_load(
    state: tauri::State<'_, AppState>,
    chat_id: String,
    before_id: Option<String>,
    limit: i64,
) -> EngineResult<Vec<Message>> {
    state
        .engine
        .chat_history_load(&chat_id, before_id.as_deref(), limit)
}

#[tauri::command]
fn message_send(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    chat_id: String,
    text: String,
    reply_to_id: Option<String>,
) -> EngineResult<Message> {
    let result = state
        .engine
        .message_send(&chat_id, &text, reply_to_id.as_deref())?;
    emit_event(&app, &state, "message_upsert", to_value(result.clone()));
    emit_dialog(&app, &state, &result.chat_id);
    emit_unread(&app, &state);
    Ok(result)
}

#[tauri::command]
fn message_edit(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message_id: String,
    text: String,
) -> EngineResult<Message> {
    let result = state.engine.message_edit(&message_id, &text)?;
    emit_event(&app, &state, "message_upsert", to_value(result.clone()));
    Ok(result)
}

#[tauri::command]
fn message_delete(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message_id: String,
    for_everyone: bool,
) -> EngineResult<DeleteResponse> {
    let outcome = state.engine.message_delete(&message_id, for_everyone)?;
    emit_event(
        &app,
        &state,
        "message_remove",
        to_value(MessageRemove {
            chat_id: outcome.chat_id.clone(),
            message_id: outcome.deleted_id.clone(),
        }),
    );
    Ok(DeleteResponse {
        deleted_id: outcome.deleted_id,
    })
}

#[tauri::command]
fn message_forward(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message_id: String,
    to_chat_id: String,
) -> EngineResult<Message> {
    let result = state.engine.message_forward(&message_id, &to_chat_id)?;
    emit_event(&app, &state, "message_upsert", to_value(result.clone()));
    emit_dialog(&app, &state, &result.chat_id);
    emit_unread(&app, &state);
    Ok(result)
}

#[tauri::command]
fn message_toggle_reaction(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message_id: String,
    emoji: String,
) -> EngineResult<Message> {
    let result = state.engine.message_toggle_reaction(&message_id, &emoji)?;
    emit_event(&app, &state, "message_upsert", to_value(result.clone()));
    Ok(result)
}

#[tauri::command]
fn media_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    message_id: String,
) -> EngineResult<DownloadStartResponse> {
    let start = state.engine.media_download(&message_id)?;
    let transfer_id = start.transfer_id.clone();
    let download_message_id = message_id.clone();
    let engine = state.engine.clone();
    let seq_counter = state.seq.clone();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut percent: u32 = 0;
        loop {
            if engine.is_transfer_cancelled(&transfer_id) {
                break;
            }
            emit_with_seq(
                &app_handle,
                &seq_counter,
                "download_progress",
                to_value(DownloadProgress {
                    transfer_id: transfer_id.clone(),
                    message_id: download_message_id.clone(),
                    percent,
                }),
            );
            if percent >= 100 {
                break;
            }
            percent = (percent + 20).min(100);
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
    });
    Ok(start)
}

#[tauri::command]
fn media_cancel(
    state: tauri::State<'_, AppState>,
    transfer_id: String,
) -> EngineResult<OkResponse> {
    state.engine.media_cancel(&transfer_id)
}

#[tauri::command]
fn search_messages(
    state: tauri::State<'_, AppState>,
    query: String,
    chat_id: Option<String>,
) -> EngineResult<Vec<SearchResult>> {
    state.engine.search_messages(&query, chat_id.as_deref())
}

#[tauri::command]
fn settings_get(state: tauri::State<'_, AppState>) -> EngineResult<Settings> {
    state.engine.settings_get()
}

#[tauri::command]
fn settings_set(state: tauri::State<'_, AppState>, patch: SettingsPatch) -> EngineResult<Settings> {
    state.engine.settings_set(patch)
}

#[tauri::command]
fn tl_invoke(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    method: String,
    params: serde_json::Value,
) -> Result<serde_json::Value, connector::RpcError> {
    let result = connector::dispatch(&*state.engine, &method, params)?;
    // Forge spec: a TL Updates result is ALSO pushed as a "tl-update"
    // Tauri event (the fake networker's updatesProcessor sink listens
    // for it). Duplicate delivery into Web K is safe: pts/seq guards in
    // apiUpdatesManager drop the second copy as a duplicate.
    if result.get("_").and_then(serde_json::Value::as_str) == Some("updates") {
        let _ = app.emit("tl-update", result.clone());
    }
    Ok(result)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let settings_path = app
                .path()
                .app_config_dir()
                .ok()
                .map(|dir| dir.join("settings.json"));
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from(".telegram-rust-desktop-data"));
            let use_mock_engine = std::env::var("TELEGRAM_ENGINE")
                .map(|value| value == "mock")
                .unwrap_or(false);
            let engine: Arc<dyn Engine> = if use_mock_engine {
                Arc::new(MockEngine::new(settings_path.clone()))
            } else {
                Arc::new(TdlibEngine::new(settings_path.clone(), app_data_dir))
            };
            // Spike bootstrap (mock engine only): seed demo credentials so
            // the Web K connector login path (auth.sendCode -> signIn) works
            // in the packaged app with no credential-entry screen yet. Real
            // TDLib wiring replaces this with keychain-held per-user
            // credentials (D4/D9) — never build-time env values.
            // Spike bootstrap (mock engine only): seed demo credentials so
            // the Web K connector login path works in the packaged mock app.
            if use_mock_engine && matches!(engine.auth_state_get(), Ok(AuthState::WaitCredentials)) {
                let _ = engine.credentials_set("1234567", "0123456789abcdef0123456789abcdef");
            }
            app.manage(AppState {
                engine,
                seq: Arc::new(AtomicU64::new(0)),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            engine_info,
            credentials_set,
            auth_state_get,
            auth_submit,
            accounts_list,
            accounts_logout,
            dialogs_load,
            chat_history_load,
            message_send,
            message_edit,
            message_delete,
            message_forward,
            message_toggle_reaction,
            media_download,
            media_cancel,
            search_messages,
            settings_get,
            settings_set,
            tl_invoke
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
