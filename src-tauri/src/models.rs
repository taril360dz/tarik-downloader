use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Download {
    pub id: String,
    pub url: String,
    pub file_name: String,
    pub destination: String,
    pub status: String,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub speed: i64,
    pub connections: i64,
    pub error: Option<String>,
    pub created_at: String,
    pub sha256: Option<String>,
    pub priority: i64,
    pub category: Option<String>,
    pub scheduled_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AddDownload {
    pub url: String,
    pub destination: String,
    pub file_name: Option<String>,
    pub connections: Option<u8>,
    pub headers: Option<Vec<HeaderPair>>,
    pub method: Option<String>,
    pub body: Option<String>,
    pub expected_sha256: Option<String>,
    pub media_type: Option<String>,
    pub scheduled_at: Option<String>,
    pub priority: Option<i64>,
    pub video_stream: Option<u32>,
    pub audio_stream: Option<u32>,
    pub subtitle_stream: Option<u32>,
    pub organize_by_category: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeaderPair { pub name: String, pub value: String }
