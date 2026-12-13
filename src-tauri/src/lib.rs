mod db;
mod engine;
mod models;

use models::{AddDownload, Download};
use parking_lot::Mutex;
use sqlx::SqlitePool;
use std::{collections::HashMap, sync::Arc};
use tauri::{Manager, State};
use tokio_util::sync::CancellationToken;
use tokio::sync::Semaphore;
use serde::{Deserialize, Serialize};
use axum::{extract::{Path as AxumPath, State as AxumState}, http::{HeaderMap, StatusCode}, response::Html, routing::{get, post, delete}, Json, Router};

#[derive(Clone, Serialize, Deserialize)]
struct BandwidthSchedule { enabled: bool, work_start: String, work_end: String, work_limit: u64, night_limit: u64 }


#[tauri::command]
fn get_start_with_windows() -> Result<bool, String> {
    #[cfg(target_os = "windows")] {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\TariksDownloader") {
            Ok(key) => key,
            Err(_) => return Ok(false),
        };
        return Ok(key.get_value::<u32, _>("StartWithWindows").unwrap_or(0) == 1);
    }
    #[cfg(not(target_os = "windows"))] { Ok(false) }
}

#[tauri::command]
fn set_start_with_windows(enabled: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")] {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (preference, _) = hkcu.create_subkey("Software\\TariksDownloader").map_err(|e| e.to_string())?;
        preference.set_value("StartWithWindows", &(if enabled { 1u32 } else { 0u32 })).map_err(|e| e.to_string())?;
        let (run, _) = hkcu.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run").map_err(|e| e.to_string())?;
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = format!("\"{}\" --background", exe.display());
            run.set_value("TariksDownloader", &command).map_err(|e| e.to_string())?;
        } else { let _ = run.delete_value("TariksDownloader"); }
        return Ok(enabled);
    }
    #[cfg(not(target_os = "windows"))] { let _ = enabled; Err("Start with system is currently supported on Windows only".into()) }
}

#[derive(Clone)]
struct Runtime { pool: SqlitePool, jobs: Arc<Mutex<HashMap<String, CancellationToken>>>, slots: Arc<Semaphore>, schedule: Arc<Mutex<Option<BandwidthSchedule>>>, language: Arc<Mutex<String>> }

#[tauri::command]
async fn set_ui_language(state: State<'_, Runtime>, language: String) -> Result<(), String> {
    if !matches!(language.as_str(), "en" | "fr" | "ar") { return Err("Unsupported interface language".into()); }
    *state.language.lock() = language.clone();
    sqlx::query("INSERT INTO settings(key,value) VALUES('ui_language',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(language).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

fn default_download_dir(app: &tauri::AppHandle) -> String {
    app.path().download_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| dirs_downloads())
}

async fn resolve_last_download_location(pool: &SqlitePool, app: &tauri::AppHandle) -> Result<String, String> {
    let saved: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='last_download_location'")
        .fetch_optional(pool).await.map_err(|e| e.to_string())?;
    if let Some(path) = saved.filter(|path| !path.trim().is_empty()) {
        return Ok(path);
    }

    let fallback = default_download_dir(app);
    sqlx::query("INSERT INTO settings(key,value) VALUES('last_download_location',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(&fallback).execute(pool).await.map_err(|e| e.to_string())?;
    Ok(fallback)
}

#[tauri::command]
async fn get_last_download_location(app: tauri::AppHandle, state: State<'_, Runtime>) -> Result<String, String> {
    resolve_last_download_location(&state.pool, &app).await
}

#[tauri::command]
async fn list_downloads(state: State<'_, Runtime>) -> Result<Vec<Download>, String> { db::list(&state.pool).await }

#[tauri::command]
async fn add_download(app: tauri::AppHandle, state: State<'_, Runtime>, mut input: AddDownload) -> Result<Download, String> {
    if input.destination.trim().is_empty() {
        input.destination = resolve_last_download_location(&state.pool, &app).await?;
    }
    let row = engine::add(&state.pool, input).await.map_err(|e| e.to_string())?;
    Ok(row)
}

fn start_job(app: tauri::AppHandle, runtime: Runtime, id: String) {
    let token = CancellationToken::new();
    { let mut jobs = runtime.jobs.lock(); if jobs.contains_key(&id) { return; } jobs.insert(id.clone(), token.clone()); }
    tauri::async_runtime::spawn(async move {
        let permit = runtime.slots.clone().acquire_owned().await;
        let result = match permit { Ok(_permit) => engine::run(app.clone(), runtime.pool.clone(), id.clone(), token).await, Err(e) => Err(anyhow::anyhow!(e.to_string())) };
        runtime.jobs.lock().remove(&id);
        if let Err(error) = result {
            let detail = error.to_string();
            let diagnostic = if detail.contains("Disk write") || detail.contains("Disk bottleneck") { format!("Disk bottleneck: {detail}") }
                else if detail.contains("HTTP 429") || detail.contains("HTTP 4") || detail.contains("HTTP 5") || detail.contains("Server returned") { format!("Server bottleneck: {detail}") }
                else if detail.contains("stalled") || detail.contains("Network") || detail.contains("request failed") { format!("Network bottleneck: {detail}") }
                else { detail };
            let _ = sqlx::query("UPDATE downloads SET status='error',error=?,speed=0 WHERE id=?").bind(diagnostic).bind(&id).execute(&runtime.pool).await;
            if let Ok(Some(row)) = sqlx::query_as::<_, Download>("SELECT id,url,file_name,destination,status,total_bytes,downloaded_bytes,speed,connections,error,created_at,sha256,priority,category,scheduled_at FROM downloads WHERE id=?").bind(&id).fetch_optional(&runtime.pool).await { use tauri::Emitter; let _ = app.emit("download-update", row); }
        }
    });
}

#[tauri::command]
async fn resume_download(app: tauri::AppHandle, state: State<'_, Runtime>, id: String) -> Result<(), String> {
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE id=?").bind(&id).fetch_one(&state.pool).await.map_err(|e| e.to_string())?;
    if exists == 0 { return Err("Download not found".into()); }
    sqlx::query("UPDATE downloads SET status='queued',error=NULL WHERE id=?").bind(&id).execute(&state.pool).await.map_err(|e| e.to_string())?;
    let _ = app; Ok(())
}

#[tauri::command]
async fn pause_download(state: State<'_, Runtime>, id: String) -> Result<(), String> {
    let token = { state.jobs.lock().get(&id).cloned() };
    if let Some(token) = token { token.cancel(); }
    else { sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?").bind(&id).execute(&state.pool).await.map_err(|e| e.to_string())?; }
    Ok(())
}

async fn wait_for_job_stop(state: &Runtime, id: &str) -> bool {
    for _ in 0..60 {
        if !state.jobs.lock().contains_key(id) { return true; }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    !state.jobs.lock().contains_key(id)
}

async fn remove_download_cache(destination: &str, file_name: &str, id: &str) -> Result<u64, String> {
    let base = std::path::PathBuf::from(destination);
    let mut removed = 0u64;
    let temp = base.join(file_name).with_extension("tdownload.tmp");
    if tokio::fs::remove_file(&temp).await.is_ok() { removed += 1; }
    let parts = base.join(format!(".tarik-{id}-parts"));
    if tokio::fs::remove_dir_all(&parts).await.is_ok() { removed += 1; }
    if let Ok(mut entries) = tokio::fs::read_dir(&base).await {
        let prefix = format!(".{id}.");
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && entry.file_type().await.map(|kind| kind.is_file()).unwrap_or(false) {
                if tokio::fs::remove_file(entry.path()).await.is_ok() { removed += 1; }
            }
        }
    }
    Ok(removed)
}

#[tauri::command]
async fn remove_download(state: State<'_, Runtime>, id: String, delete_file: bool) -> Result<(), String> {
    let token = { state.jobs.lock().get(&id).cloned() };
    if let Some(token) = token { token.cancel(); }
    if !wait_for_job_stop(&state, &id).await {
        return Err("The download is still stopping. Please try again in a moment.".into());
    }
    let row = sqlx::query_as::<_, (String, String, String, i64, String)>(
        "SELECT destination,file_name,COALESCE(category,'Other'),organize_by_category,status FROM downloads WHERE id=?"
    ).bind(&id).fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    if let Some((destination, file_name, category, organized, status)) = row {
        let folder = if organized != 0 { std::path::PathBuf::from(&destination).join(category) } else { std::path::PathBuf::from(&destination) };
        if status != "completed" {
            remove_download_cache(folder.to_string_lossy().as_ref(), &file_name, &id).await?;
        } else if delete_file {
            let file = folder.join(&file_name);
            if file.exists() { tokio::fs::remove_file(file).await.map_err(|e| format!("Could not delete downloaded file: {e}"))?; }
        }
    }
    sqlx::query("DELETE FROM downloads WHERE id=?").bind(id).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn clear_unfinished_cache(state: State<'_, Runtime>) -> Result<u64, String> {
    let rows = sqlx::query_as::<_, (String, String, String, String, i64)>(
        "SELECT id,destination,file_name,COALESCE(category,'Other'),organize_by_category FROM downloads WHERE status!='completed'"
    ).fetch_all(&state.pool).await.map_err(|e| e.to_string())?;
    let ids: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
    for id in &ids {
        let token = { state.jobs.lock().get(id).cloned() };
        if let Some(token) = token { token.cancel(); }
    }
    for id in &ids {
        if !wait_for_job_stop(&state, id).await {
            return Err("One or more downloads are still stopping. Please try again in a moment.".into());
        }
    }
    let mut removed = 0u64;
    for (id, destination, file_name, category, organized) in rows {
        let folder = if organized != 0 { std::path::PathBuf::from(destination).join(category) } else { std::path::PathBuf::from(destination) };
        removed += remove_download_cache(folder.to_string_lossy().as_ref(), &file_name, &id).await?;
        sqlx::query("UPDATE downloads SET downloaded_bytes=0,speed=0 WHERE id=? AND status!='completed'")
            .bind(id).execute(&state.pool).await.map_err(|e| e.to_string())?;
    }
    Ok(removed)
}

#[tauri::command]
async fn set_download_limit(state: State<'_, Runtime>, bytes_per_second: u64) -> Result<(), String> {
    engine::set_global_limit(bytes_per_second);
    sqlx::query("INSERT INTO settings(key,value) VALUES('global_limit',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(bytes_per_second.to_string()).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn set_proxy(state: State<'_, Runtime>, proxy: Option<String>) -> Result<(), String> {
    if let Some(value) = proxy.as_deref() {
        let parsed = url::Url::parse(value).map_err(|e| format!("Invalid proxy URL: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https" | "socks5") { return Err("Proxy must use http, https or socks5".into()); }
    }
    engine::set_proxy(proxy.clone());
    sqlx::query("INSERT INTO settings(key,value) VALUES('proxy',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(proxy.unwrap_or_default()).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn get_proxy(state: State<'_, Runtime>) -> Result<Option<String>, String> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='proxy'").fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(value.filter(|v| !v.is_empty()))
}

#[tauri::command]
async fn set_download_priority(state: State<'_, Runtime>, id: String, priority: i64) -> Result<(), String> {
    sqlx::query("UPDATE downloads SET priority=? WHERE id=?").bind(priority.clamp(-10, 10)).bind(id).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn get_download_limit(state: State<'_, Runtime>) -> Result<u64, String> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='global_limit'").fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(value.and_then(|v| v.parse().ok()).unwrap_or(0))
}

#[tauri::command]
async fn set_bandwidth_schedule(state: State<'_, Runtime>, schedule: BandwidthSchedule) -> Result<(), String> {
    for value in [&schedule.work_start, &schedule.work_end] {
        if chrono::NaiveTime::parse_from_str(value, "%H:%M").is_err() { return Err("Schedule times must use HH:MM format".into()); }
    }
    sqlx::query("INSERT INTO settings(key,value) VALUES('bandwidth_schedule',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(serde_json::to_string(&schedule).map_err(|e| e.to_string())?).execute(&state.pool).await.map_err(|e| e.to_string())?;
    if !schedule.enabled {
        let base_limit: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='global_limit'").fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
        engine::set_global_limit(base_limit.and_then(|v| v.parse().ok()).unwrap_or(0));
    }
    *state.schedule.lock() = Some(schedule);
    Ok(())
}

#[tauri::command]
async fn get_bandwidth_schedule(state: State<'_, Runtime>) -> Result<Option<BandwidthSchedule>, String> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='bandwidth_schedule'").fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(value.and_then(|v| serde_json::from_str(&v).ok()))
}

fn apply_bandwidth_schedule(schedule: &Option<BandwidthSchedule>) {
    let Some(config) = schedule.as_ref().filter(|s| s.enabled) else { return; };
    let now = chrono::Local::now().format("%H:%M").to_string();
    let in_work_window = if config.work_start <= config.work_end { now >= config.work_start && now < config.work_end } else { now >= config.work_start || now < config.work_end };
    engine::set_global_limit(if in_work_window { config.work_limit } else { config.night_limit });
}


#[derive(Clone)]
struct RemoteApi { runtime: Runtime, token: String }

fn authorize(headers: &HeaderMap, token: &str) -> Result<(), (StatusCode, String)> {
    let expected = format!("Bearer {token}");
    match headers.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        Some(value) if value == expected => Ok(()),
        _ => Err((StatusCode::UNAUTHORIZED, "Invalid or missing access token".into())),
    }
}

async fn remote_index() -> Html<&'static str> { Html(include_str!("../remote/index.html")) }
async fn remote_status(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    let limit: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='global_limit'").fetch_optional(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
    let rows = db::list(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e))?;
    let active = rows.iter().filter(|d| d.status == "downloading").count();
    let queued = rows.iter().filter(|d| d.status == "queued").count();
    let total_downloaded: i64 = rows.iter().map(|d| d.downloaded_bytes).sum();
    let total_speed: i64 = rows.iter().map(|d| d.speed.max(0)).sum();
    Ok(Json(serde_json::json!({"ok":true,"application":"Tarik's Downloader","version":env!("CARGO_PKG_VERSION"),"global_limit":limit.and_then(|v|v.parse::<u64>().ok()).unwrap_or(0),"active":active,"queued":queued,"total_downloaded":total_downloaded,"total_speed":total_speed,"downloads":rows.len()})))
}
async fn remote_list(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap) -> Result<Json<Vec<Download>>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    db::list(&api.runtime.pool).await.map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}
async fn remote_add(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, Json(input): Json<AddDownload>) -> Result<Json<Download>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    if !(input.url.starts_with("https://") || input.url.starts_with("http://")) { return Err((StatusCode::BAD_REQUEST, "Only HTTP and HTTPS URLs are accepted".into())); }
    if input.destination.trim().is_empty() { return Err((StatusCode::BAD_REQUEST, "A destination folder is required".into())); }
    engine::add(&api.runtime.pool, input).await.map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn remote_pause(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, AxumPath(id): AxumPath<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    // Do not keep the parking_lot guard alive across the database await:
    // Axum handlers must return a Send future.
    let job_token = { api.runtime.jobs.lock().get(&id).cloned() };
    if let Some(token) = job_token {
        token.cancel();
    } else {
        sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?")
            .bind(&id)
            .execute(&api.runtime.pool)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    Ok(Json(serde_json::json!({"ok":true})))
}
async fn remote_resume(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, AxumPath(id): AxumPath<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    let result = sqlx::query("UPDATE downloads SET status='queued',error=NULL WHERE id=? AND status!='completed'").bind(&id).execute(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
    if result.rows_affected()==0 { return Err((StatusCode::NOT_FOUND,"Download not found or already completed".into())); }
    Ok(Json(serde_json::json!({"ok":true})))
}

async fn remote_retry(api: AxumState<RemoteApi>, headers: HeaderMap, id: AxumPath<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    remote_resume(api, headers, id).await
}

#[derive(Deserialize)]
struct RemoteLimitInput { bytes_per_second: u64 }
#[derive(Deserialize)]
struct RemotePriorityInput { priority: i64 }
async fn remote_set_limit(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, Json(input): Json<RemoteLimitInput>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    let limit = input.bytes_per_second.min(1024 * 1024 * 1024);
    engine::set_global_limit(limit);
    sqlx::query("INSERT INTO settings(key,value) VALUES('global_limit',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(limit.to_string()).execute(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
    Ok(Json(serde_json::json!({"ok":true,"bytes_per_second":limit})))
}
async fn remote_set_priority(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, AxumPath(id): AxumPath<String>, Json(input): Json<RemotePriorityInput>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    let result=sqlx::query("UPDATE downloads SET priority=? WHERE id=?").bind(input.priority.clamp(-10,10)).bind(&id).execute(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
    if result.rows_affected()==0 { return Err((StatusCode::NOT_FOUND,"Download not found".into())); }
    Ok(Json(serde_json::json!({"ok":true})))
}
async fn remote_remove(AxumState(api): AxumState<RemoteApi>, headers: HeaderMap, AxumPath(id): AxumPath<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    authorize(&headers, &api.token)?;
    let job_token = { api.runtime.jobs.lock().get(&id).cloned() };
    if let Some(token) = job_token { token.cancel(); }
    sqlx::query("DELETE FROM downloads WHERE id=?").bind(&id).execute(&api.runtime.pool).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR,e.to_string()))?;
    Ok(Json(serde_json::json!({"ok":true})))
}

#[derive(Serialize)]
struct RemoteAccessConfig { enabled: bool, token: String, port: u16 }
#[tauri::command]
async fn get_remote_access_config(state: State<'_, Runtime>) -> Result<RemoteAccessConfig, String> {
    let enabled: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='remote_access_enabled'").fetch_optional(&state.pool).await.map_err(|e|e.to_string())?;
    let token: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='remote_access_token'").fetch_optional(&state.pool).await.map_err(|e|e.to_string())?;
    Ok(RemoteAccessConfig { enabled: enabled.as_deref()==Some("1"), token: token.unwrap_or_default(), port: 47821 })
}
#[tauri::command]
async fn set_remote_access_enabled(state: State<'_, Runtime>, enabled: bool) -> Result<(), String> {
    sqlx::query("INSERT INTO settings(key,value) VALUES('remote_access_enabled',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(if enabled {"1"} else {"0"}).execute(&state.pool).await.map_err(|e|e.to_string())?;
    Ok(())
}
#[tauri::command]
async fn rotate_remote_access_token(state: State<'_, Runtime>) -> Result<String, String> {
    let token = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    sqlx::query("INSERT INTO settings(key,value) VALUES('remote_access_token',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&token).execute(&state.pool).await.map_err(|e|e.to_string())?;
    Ok(token)
}

#[derive(Deserialize)]
struct ExtensionMessage { request_id: String, #[serde(default, rename="type")] kind: Option<String>, #[serde(default)] url: Option<String>, filename: Option<String>, referer: Option<String>, media_type: Option<String>, cookie: Option<String>, video_stream: Option<u32>, audio_stream: Option<u32>, subtitle_stream: Option<u32>, organize_by_category: Option<bool> }

#[derive(Serialize, Deserialize, Clone)]
struct CategoryRules { extensions: HashMap<String, String> }
#[tauri::command]
async fn set_download_category(state: State<'_, Runtime>, id: String, category: String) -> Result<(), String> {
    let category = category.trim();
    if category.is_empty() || category.len() > 48 { return Err("Category must contain between 1 and 48 characters".into()); }
    let (destination, file_name, old_category, organized, status): (String, String, Option<String>, i64, String) = sqlx::query_as("SELECT destination,file_name,category,organize_by_category,status FROM downloads WHERE id=?").bind(&id).fetch_one(&state.pool).await.map_err(|e| e.to_string())?;
    if status == "downloading" { return Err("Pause the download before changing its category".into()); }
    if organized != 0 && status == "completed" && old_category.as_deref() != Some(category) {
        let base = std::path::PathBuf::from(&destination);
        let old_path = base.join(old_category.unwrap_or_else(|| "Other".into())).join(&file_name);
        let new_dir = base.join(category);
        if old_path.exists() {
            tokio::fs::create_dir_all(&new_dir).await.map_err(|e| e.to_string())?;
            let new_path = new_dir.join(&file_name);
            if new_path.exists() { return Err(format!("A file named '{}' already exists in the target category folder", file_name)); }
            tokio::fs::rename(&old_path, &new_path).await.map_err(|e| format!("Could not move the file to its new category folder: {e}"))?;
        }
    }
    sqlx::query("UPDATE downloads SET category=? WHERE id=?").bind(category).bind(id).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}
#[tauri::command]
async fn get_category_rules(state: State<'_, Runtime>) -> Result<HashMap<String, String>, String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='category_rules'").fetch_optional(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(raw.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}
#[tauri::command]
async fn set_category_rules(state: State<'_, Runtime>, rules: HashMap<String, String>) -> Result<(), String> {
    if rules.len() > 300 { return Err("Too many category rules".into()); }
    let mut clean = HashMap::new();
    for (extension, category) in rules {
        let ext = extension.trim().trim_start_matches('.').to_ascii_lowercase();
        let cat = category.trim();
        if ext.is_empty() || ext.len() > 12 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) || cat.is_empty() || cat.len() > 48 { return Err(format!("Invalid category rule for extension '{extension}'")); }
        clean.insert(ext, cat.to_string());
    }
    let raw = serde_json::to_string(&clean).map_err(|e| e.to_string())?;
    sqlx::query("INSERT INTO settings(key,value) VALUES('category_rules',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(raw).execute(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(())
}
#[derive(Serialize)]
struct DependencyStatus { name: String, installed: bool, path: Option<String>, version: Option<String>, package_id: String }
#[tauri::command]
async fn get_dependencies() -> Result<Vec<DependencyStatus>, String> {
    let mut result = Vec::new();
    let output = std::process::Command::new("where.exe").arg("ffmpeg.exe").output();
    let path = output.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.lines().next().map(str::to_string));
    let mut version = None;
    if let Some(ref p) = path { version = std::process::Command::new(p).arg("-version").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.lines().next().map(str::to_string)); }
    result.push(DependencyStatus { name: "FFmpeg".into(), installed: path.is_some(), path, version, package_id: "Gyan.FFmpeg.Shared".into() });
    Ok(result)
}
#[tauri::command]
async fn install_dependency(scope: String) -> Result<String, String> {
    if !matches!(scope.as_str(), "user" | "machine") { return Err("Installation scope must be user or machine".into()); }
    tokio::task::spawn_blocking(move || {
        let mut command = std::process::Command::new("winget");
        command.args(["install", "--id", "Gyan.FFmpeg.Shared", "--exact", "--source", "winget", "--accept-package-agreements", "--accept-source-agreements", "--silent", "--scope"]).arg(&scope);
        let status = command.status().map_err(|e| format!("Could not start Windows Package Manager (winget): {e}. Install App Installer from Microsoft Store and retry."))?;
        if status.success() { Ok(format!("FFmpeg installation completed for {scope} scope. Restart the application and run diagnostics.")) }
        else { Err(format!("winget installation failed with exit code {:?}. Check winget availability and permissions.", status.code())) }
    }).await.map_err(|e| format!("Dependency installer task failed: {e}"))?
}
#[tauri::command]
async fn list_notifications(state: State<'_, Runtime>) -> Result<Vec<serde_json::Value>, String> {
    let rows = sqlx::query_as::<_, (String,String,String,String,String,i64)>("SELECT id,kind,title,message,created_at,read FROM notifications ORDER BY created_at DESC LIMIT 100").fetch_all(&state.pool).await.map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|(id,kind,title,message,created_at,read)| serde_json::json!({"id":id,"kind":kind,"title":title,"message":message,"created_at":created_at,"read":read != 0})).collect())
}
#[tauri::command]
async fn mark_notifications_read(state: State<'_, Runtime>) -> Result<(), String> {
    sqlx::query("UPDATE notifications SET read=1").execute(&state.pool).await.map_err(|e| e.to_string())?; Ok(())
}

fn dirs_downloads() -> String {
    #[cfg(target_os = "windows")] { return std::env::var("USERPROFILE").map(|p| format!("{}\\Downloads",p)).unwrap_or_else(|_| ".".into()); }
    #[cfg(not(target_os = "windows"))] { return std::env::var("HOME").map(|p| format!("{}/Downloads",p)).unwrap_or_else(|_| ".".into()); }
}

#[derive(Serialize)]
struct DiagnosticItem { name: String, ok: bool, detail: String }
#[tauri::command]
async fn run_diagnostics(state: State<'_, Runtime>) -> Result<Vec<DiagnosticItem>, String> {
    let mut results = Vec::new();
    let db_ok = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM downloads").fetch_one(&state.pool).await.is_ok();
    results.push(DiagnosticItem { name: "Download database".into(), ok: db_ok, detail: if db_ok { "Database is accessible".into() } else { "Database query failed".into() } });
    let ffmpeg = std::process::Command::new("ffmpeg").arg("-version").output().map(|o| o.status.success()).unwrap_or(false);
    results.push(DiagnosticItem { name: "FFmpeg".into(), ok: ffmpeg, detail: if ffmpeg { "Available on PATH".into() } else { "Not found on PATH; install it from Libraries & Dependencies for HLS/DASH processing".into() } });
    let winget = std::process::Command::new("winget").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    results.push(DiagnosticItem { name: "Windows Package Manager".into(), ok: winget, detail: if winget { "winget is available for optional dependency installation".into() } else { "winget not found; install App Installer from Microsoft Store to use the dependency installer".into() } });
    #[cfg(target_os = "windows")]
    {
        let disk = std::process::Command::new("powershell").args(["-NoProfile", "-Command", "[math]::Round((Get-PSDrive -Name C).Free / 1GB, 1)"]).output();
        let free_gb = disk.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.trim().parse::<f64>().ok());
        let ok = free_gb.map(|v| v >= 5.0).unwrap_or(false);
        results.push(DiagnosticItem { name: "System drive space".into(), ok, detail: free_gb.map(|v| format!("{v:.1} GB free on C:")).unwrap_or_else(|| "Could not determine free space on C:".into()) });
    }
    let engine_test = engine::diagnostic_check().await;
    results.push(DiagnosticItem { name: "HTTP download engine".into(), ok: engine_test.is_ok(), detail: engine_test.map(|v| v).unwrap_or_else(|e| e.to_string()) });
    #[cfg(target_os = "windows")]
    for (name, key) in [("Firefox native host", "HKCU\\Software\\Mozilla\\NativeMessagingHosts\\com.tarik.downloader"), ("Chrome native host", "HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\com.tarik.downloader"), ("Edge native host", "HKCU\\Software\\Microsoft\\Edge\\NativeMessagingHosts\\com.tarik.downloader")] {
        let ok = std::process::Command::new("reg").args(["query", key]).output().map(|o| o.status.success()).unwrap_or(false);
        results.push(DiagnosticItem { name: name.into(), ok, detail: if ok { "Registry entry found".into() } else { "Not registered for this Windows user".into() } });
    }
    #[cfg(not(target_os = "windows"))]
    results.push(DiagnosticItem { name: "Browser native host".into(), ok: false, detail: "Check the platform native-messaging manifest".into() });
    Ok(results)
}

async fn resolved_download_path(pool: &SqlitePool, id: &str) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let (destination, file_name, category, organized): (String, String, String, i64) =
        sqlx::query_as("SELECT destination,file_name,COALESCE(category,'Other'),organize_by_category FROM downloads WHERE id=?")
            .bind(id).fetch_one(pool).await.map_err(|e| e.to_string())?;
    let folder = if organized != 0 { std::path::PathBuf::from(destination).join(category) } else { std::path::PathBuf::from(destination) };
    let file = folder.join(file_name);
    Ok((folder, file))
}

#[tauri::command]
async fn open_download_folder(state: State<'_, Runtime>, id: String) -> Result<(), String> {
    let (folder, _) = resolved_download_path(&state.pool, &id).await?;
    if !folder.exists() { return Err(format!("Download folder does not exist: {}", folder.display())); }
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer.exe").arg(folder).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(folder).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open").arg(folder).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn open_download_file(state: State<'_, Runtime>, id: String) -> Result<(), String> {
    let (_, file) = resolved_download_path(&state.pool, &id).await?;
    if !file.is_file() { return Err(format!("Downloaded file does not exist: {}", file.display())); }
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer.exe").arg(file).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(file).spawn().map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open").arg(file).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn ensure_firefox_native_host<R: tauri::Runtime>(app: &tauri::App<R>) {
    let host = app.path().resource_dir().ok().map(|p| p.join("tarik-native-host.exe"));
    let Some(host) = host.filter(|p| p.exists()) else { return; };
    let Ok(appdata) = std::env::var("APPDATA") else { return; };
    let dir = std::path::PathBuf::from(appdata).join("TariksDownloader").join("NativeMessagingHosts");
    if std::fs::create_dir_all(&dir).is_err() { return; }
    let manifest = dir.join("com.tarik.downloader.firefox.json");
    let value = serde_json::json!({"name":"com.tarik.downloader","description":"Tarik Downloader native messaging host","path":host.to_string_lossy(),"type":"stdio","allowed_extensions":["tariks-downloader@local"]});
    if let Ok(bytes) = serde_json::to_vec_pretty(&value) {
        if std::fs::write(&manifest, bytes).is_ok() {
            let manifest_string = manifest.to_string_lossy().to_string();
            let _ = std::process::Command::new("reg").args(["add", "HKCU\\Software\\Mozilla\\NativeMessagingHosts\\com.tarik.downloader", "/ve", "/t", "REG_SZ", "/d", manifest_string.as_str(), "/f"]).output();
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            #[cfg(target_os = "windows")]
            ensure_firefox_native_host(app);
            let db_path = data_dir.join("tarik-downloads.sqlite3");
            let pool = tauri::async_runtime::block_on(db::init(&db_path)).map_err(std::io::Error::other)?;
            let saved_limit: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='global_limit'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            engine::set_global_limit(saved_limit.and_then(|v| v.parse().ok()).unwrap_or(0));
            let saved_proxy: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='proxy'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            engine::set_proxy(saved_proxy.filter(|v| !v.is_empty()));
            let saved_schedule: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='bandwidth_schedule'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            let schedule: Option<BandwidthSchedule> = saved_schedule.and_then(|v| serde_json::from_str(&v).ok());
            let saved_language: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='ui_language'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            let language = saved_language.filter(|v| matches!(v.as_str(), "en" | "fr" | "ar")).unwrap_or_else(|| "en".into());
            apply_bandwidth_schedule(&schedule);
            let runtime = Runtime { pool: pool.clone(), jobs: Arc::new(Mutex::new(HashMap::new())), slots: Arc::new(Semaphore::new(3)), schedule: Arc::new(Mutex::new(schedule)), language: Arc::new(Mutex::new(language)) };
            app.manage(runtime.clone());
            if std::env::args().any(|arg| arg == "--background") {
                if let Some(window) = app.get_webview_window("main") { let _ = window.hide(); }
            }
            let remote_enabled: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='remote_access_enabled'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            let mut remote_token: Option<String> = tauri::async_runtime::block_on(sqlx::query_scalar("SELECT value FROM settings WHERE key='remote_access_token'").fetch_optional(&pool)).map_err(std::io::Error::other)?;
            if remote_token.as_deref().unwrap_or("").is_empty() {
                let generated = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
                tauri::async_runtime::block_on(sqlx::query("INSERT INTO settings(key,value) VALUES('remote_access_token',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&generated).execute(&pool)).map_err(std::io::Error::other)?;
                remote_token = Some(generated);
            }
            if remote_enabled.as_deref()==Some("1") {
                let api = RemoteApi { runtime: runtime.clone(), token: remote_token.unwrap_or_default() };
                tauri::async_runtime::spawn(async move {
                    let router = Router::new().route("/", get(remote_index)).route("/api/status", get(remote_status)).route("/api/downloads", get(remote_list).post(remote_add)).route("/api/downloads/:id/pause", post(remote_pause)).route("/api/downloads/:id/resume", post(remote_resume)).route("/api/downloads/:id/retry", post(remote_retry)).route("/api/downloads/:id", delete(remote_remove)).route("/api/downloads/:id/priority", post(remote_set_priority)).route("/api/settings/limit", post(remote_set_limit)).with_state(api);
                    match tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, 47821)).await {
                        Ok(listener) => { if let Err(error)=axum::serve(listener,router).await { eprintln!("Remote dashboard stopped: {error}"); } },
                        Err(error) => eprintln!("Could not start remote dashboard on port 47821: {error}"),
                    }
                });
            }
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = db::list(&pool).await;
                let request_dir = data_dir.join("native-requests");
                let response_dir = data_dir.join("native-responses");
                let _ = std::fs::create_dir_all(&request_dir);
                let _ = std::fs::create_dir_all(&response_dir);
                let mut ticker = tokio::time::interval(std::time::Duration::from_millis(300));
                loop {
                    ticker.tick().await;
                    apply_bandwidth_schedule(&runtime.schedule.lock().clone());
                    let now = chrono::Utc::now().to_rfc3339();
                    if let Ok(rows) = sqlx::query_as::<_, (String,)>("SELECT id FROM downloads WHERE status='queued' AND (scheduled_at IS NULL OR scheduled_at='' OR scheduled_at<=?) ORDER BY priority DESC, created_at ASC LIMIT 3").bind(&now).fetch_all(&runtime.pool).await {
                        for (id,) in rows { start_job(app_handle.clone(), runtime.clone(), id); }
                    }
                    if let Ok(entries) = std::fs::read_dir(&request_dir) {
                        for entry in entries.flatten() {
                            let path = entry.path();
                            if path.extension().and_then(|v| v.to_str()) != Some("json") { continue; }
                            let result: serde_json::Value = async {
                                let content = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
                                let message: ExtensionMessage = serde_json::from_slice(&content).map_err(|e| e.to_string())?;
                                if message.kind.as_deref() == Some("ping") {
                                    return Ok::<serde_json::Value, String>(serde_json::json!({"ok":true,"app":"Tarik's Downloader","version":"0.6.2","protocol":1,"language":runtime.language.lock().clone()}));
                                }
                                let url = message.url.clone().unwrap_or_default();
                                if !(url.starts_with("http://") || url.starts_with("https://")) { return Err("Only HTTP and HTTPS URLs are accepted".to_string()); }
                                if let Some(existing_id) = sqlx::query_scalar::<_, String>("SELECT download_id FROM extension_requests WHERE request_id=?").bind(&message.request_id).fetch_optional(&runtime.pool).await.map_err(|e| e.to_string())? {
                                    let existing = sqlx::query_as::<_, Download>("SELECT id,url,file_name,destination,status,total_bytes,downloaded_bytes,speed,connections,error,created_at,sha256,priority,category,scheduled_at FROM downloads WHERE id=?").bind(existing_id).fetch_one(&runtime.pool).await.map_err(|e| e.to_string())?;
                                    return Ok::<serde_json::Value, String>(serde_json::json!({"ok":true,"download":existing,"duplicate":true}));
                                }
                                let request_id = message.request_id.clone();
                                let destination = resolve_last_download_location(&runtime.pool, &app_handle).await?;
                                let mut request_headers = Vec::new();
                                if let Some(referer) = message.referer.filter(|v| !v.trim().is_empty()) { request_headers.push(models::HeaderPair { name: "Referer".into(), value: referer }); }
                                if let Some(cookie) = message.cookie.filter(|v| !v.trim().is_empty()) { request_headers.push(models::HeaderPair { name: "Cookie".into(), value: cookie }); }
                                let input = models::AddDownload { url, destination, file_name: message.filename, connections: Some(16), headers: if request_headers.is_empty() { None } else { Some(request_headers) }, method: None, body: None, expected_sha256: None, media_type: message.media_type, scheduled_at: None, priority: None, video_stream: message.video_stream, audio_stream: message.audio_stream, subtitle_stream: message.subtitle_stream, organize_by_category: Some(message.organize_by_category.unwrap_or(true)) };
                                let row = engine::add(&runtime.pool, input).await.map_err(|e| e.to_string())?;
                                sqlx::query("INSERT INTO extension_requests(request_id,download_id,created_at) VALUES(?,?,?)")
                                    .bind(request_id).bind(&row.id).bind(chrono::Utc::now().to_rfc3339()).execute(&runtime.pool).await.map_err(|e| e.to_string())?;
                                use tauri::Emitter;
                                let _ = app_handle.emit("download-update", row.clone());
                                Ok::<serde_json::Value, String>(serde_json::json!({"ok":true,"download":row}))
                            }.await.unwrap_or_else(|error| serde_json::json!({"ok":false,"error":error}));
                            let response_name = path.file_name().unwrap_or_default();
                            let response_path = response_dir.join(response_name);
                            if let Ok(bytes) = serde_json::to_vec(&result) {
                                let temp = response_path.with_extension("tmp");
                                if tokio::fs::write(&temp, bytes).await.is_ok() { let _ = tokio::fs::rename(temp, response_path).await; }
                            }
                            let _ = tokio::fs::remove_file(path).await;
                        }
                    }
                }
            });
            let show = tauri::menu::MenuItem::with_id(app, "show", "Open Tarik's Downloader", true, None::<&str>)?;
            let quit = tauri::menu::MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&show, &quit])?;
            // Tauri 2.13 exposes raw RGBA constructors rather than Image::from_bytes.
            // Decode the bundled PNG first, then hand Tauri owned RGBA pixels.
            let decoded_icon = image::load_from_memory(include_bytes!("../icons/icon.png"))
                .map_err(std::io::Error::other)?
                .to_rgba8();
            let (icon_width, icon_height) = decoded_icon.dimensions();
            let icon = tauri::image::Image::new_owned(
                decoded_icon.into_raw(),
                icon_width,
                icon_height,
            );
            tauri::tray::TrayIconBuilder::new().icon(icon).menu(&menu).tooltip("Tarik's Downloader")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => { if let Some(window) = app.get_webview_window("main") { let _ = window.show(); let _ = window.unminimize(); let _ = window.set_focus(); } },
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click { button: tauri::tray::MouseButton::Left, button_state: tauri::tray::MouseButtonState::Up, .. } = event {
                        if let Some(window) = tray.app_handle().get_webview_window("main") { let _ = window.show(); let _ = window.unminimize(); let _ = window.set_focus(); }
                    }
                }).build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![list_downloads, add_download, pause_download, resume_download, remove_download, clear_unfinished_cache, open_download_file, set_download_limit, get_download_limit, set_proxy, get_proxy, set_download_priority, set_bandwidth_schedule, get_bandwidth_schedule, open_download_folder, run_diagnostics, get_remote_access_config, set_remote_access_enabled, rotate_remote_access_token, set_download_category, get_category_rules, set_category_rules, get_dependencies, install_dependency, list_notifications, mark_notifications_read, get_start_with_windows, set_start_with_windows, set_ui_language, get_last_download_location])
        .run(tauri::generate_context!())
        .expect("error while running Tarik's Downloader");
}
