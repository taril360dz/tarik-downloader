use sqlx::{sqlite::{SqliteConnectOptions, SqlitePoolOptions}, SqlitePool};
use std::{str::FromStr, path::Path};
use crate::models::Download;

pub async fn init(path: &Path) -> Result<SqlitePool, String> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    let options = SqliteConnectOptions::from_str(&format!("sqlite:{}", path.to_string_lossy()))
        .map_err(|e| e.to_string())?.create_if_missing(true).journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new().max_connections(5).connect_with(options).await.map_err(|e| e.to_string())?;
    sqlx::query("CREATE TABLE IF NOT EXISTS downloads (id TEXT PRIMARY KEY, url TEXT NOT NULL, file_name TEXT NOT NULL, destination TEXT NOT NULL, status TEXT NOT NULL, total_bytes INTEGER NOT NULL DEFAULT 0, downloaded_bytes INTEGER NOT NULL DEFAULT 0, speed INTEGER NOT NULL DEFAULT 0, connections INTEGER NOT NULL DEFAULT 8, error TEXT, created_at TEXT NOT NULL, headers TEXT, method TEXT, body TEXT, segments TEXT, etag TEXT, last_modified TEXT, sha256 TEXT, expected_sha256 TEXT, media_type TEXT, scheduled_at TEXT, priority INTEGER NOT NULL DEFAULT 0, category TEXT)")
        .execute(&pool).await.map_err(|e| e.to_string())?;
    sqlx::query("CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").execute(&pool).await.map_err(|e| e.to_string())?;
    sqlx::query("INSERT OR IGNORE INTO settings(key,value) VALUES('category_rules','{}')").execute(&pool).await.map_err(|e| e.to_string())?;
    sqlx::query("CREATE TABLE IF NOT EXISTS notifications (id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL, message TEXT NOT NULL, created_at TEXT NOT NULL, read INTEGER NOT NULL DEFAULT 0)").execute(&pool).await.map_err(|e| e.to_string())?;
    sqlx::query("CREATE TABLE IF NOT EXISTS extension_requests (request_id TEXT PRIMARY KEY, download_id TEXT NOT NULL, created_at TEXT NOT NULL)").execute(&pool).await.map_err(|e| e.to_string())?;
    for migration in [
        "ALTER TABLE downloads ADD COLUMN etag TEXT",
        "ALTER TABLE downloads ADD COLUMN last_modified TEXT",
        "ALTER TABLE downloads ADD COLUMN sha256 TEXT",
        "ALTER TABLE downloads ADD COLUMN expected_sha256 TEXT",
        "ALTER TABLE downloads ADD COLUMN media_type TEXT",
        "ALTER TABLE downloads ADD COLUMN scheduled_at TEXT",
        "ALTER TABLE downloads ADD COLUMN priority INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE downloads ADD COLUMN category TEXT",
        "ALTER TABLE downloads ADD COLUMN video_stream INTEGER",
        "ALTER TABLE downloads ADD COLUMN audio_stream INTEGER",
        "ALTER TABLE downloads ADD COLUMN subtitle_stream INTEGER",
        "ALTER TABLE downloads ADD COLUMN organize_by_category INTEGER NOT NULL DEFAULT 0",
    ] { let _ = sqlx::query(migration).execute(&pool).await; }
    sqlx::query("UPDATE downloads SET status='paused', speed=0 WHERE status='downloading'").execute(&pool).await.map_err(|e| e.to_string())?;
    Ok(pool)
}
pub async fn list(pool: &SqlitePool) -> Result<Vec<Download>, String> {
    sqlx::query_as::<_, Download>("SELECT id,url,file_name,destination,status,total_bytes,downloaded_bytes,speed,connections,error,created_at,sha256,priority,category,scheduled_at FROM downloads ORDER BY priority DESC, created_at DESC")
        .fetch_all(pool).await.map_err(|e| e.to_string())
}
