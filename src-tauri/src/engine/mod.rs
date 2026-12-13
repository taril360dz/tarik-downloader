use anyhow::{anyhow, Context, Result};
use sha2::Digest;
use futures_util::stream::{self, StreamExt};
use reqwest::{header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_RANGE, RANGE}, Client, Method, Response};
use sqlx::SqlitePool;
use std::{collections::HashMap, path::PathBuf, sync::{Arc, atomic::{AtomicU64, Ordering}, LazyLock}, time::{Duration, Instant}};
use tauri::{AppHandle, Emitter};
use tokio::{fs, io::{AsyncWriteExt, AsyncBufReadExt, AsyncReadExt, BufReader, BufWriter}, process::Command, sync::Semaphore};
use std::process::Stdio;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use crate::models::{AddDownload, Download, HeaderPair};

static GLOBAL_LIMIT: AtomicU64 = AtomicU64::new(0);
static GLOBAL_PROXY: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));
pub fn set_proxy(proxy: Option<String>) { *GLOBAL_PROXY.lock() = proxy.filter(|v| !v.trim().is_empty()); }
static LIMIT_CLOCK: LazyLock<Mutex<Instant>> = LazyLock::new(|| Mutex::new(Instant::now()));
static HOST_LIMITS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HOST_LAST_TUNE: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HOST_SEMAPHORES: LazyLock<Mutex<HashMap<String, Arc<Semaphore>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn host_key(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| format!("{}:{}", h, u.port_or_known_default().unwrap_or(443)))).unwrap_or_else(|| "unknown".into())
}

fn host_connection_limit(url: &str, requested: usize) -> usize {
    let key = host_key(url);
    let mut limits = HOST_LIMITS.lock();
    let limit = limits.entry(key).or_insert(4);
    requested.min(*limit).max(1)
}

fn host_semaphore(url: &str) -> Arc<Semaphore> {
    let key = host_key(url);
    let mut gates = HOST_SEMAPHORES.lock();
    gates.entry(key).or_insert_with(|| Arc::new(Semaphore::new(8))).clone()
}

fn tune_host(url: &str, status: u16, latency: Duration) {
    let key = host_key(url);
    let mut last = HOST_LAST_TUNE.lock();
    if last.get(&key).is_some_and(|v| v.elapsed() < Duration::from_secs(3)) { return; }
    last.insert(key.clone(), Instant::now());
    let mut limits = HOST_LIMITS.lock();
    let limit = limits.entry(key).or_insert(4);
    if status == 429 || status == 503 || status == 502 || latency > Duration::from_secs(8) {
        *limit = (*limit / 2).max(1);
    } else if status < 400 && latency < Duration::from_secs(2) {
        *limit = (*limit + 1).min(16);
    }
}

pub fn set_global_limit(bytes_per_second: u64) { GLOBAL_LIMIT.store(bytes_per_second, Ordering::Relaxed); }

async fn throttle(bytes: usize, cancel: &CancellationToken) -> bool {
    let limit = GLOBAL_LIMIT.load(Ordering::Relaxed);
    if limit == 0 { return !cancel.is_cancelled(); }
    let wait = { let mut next = LIMIT_CLOCK.lock(); let now = Instant::now(); let start = (*next).max(now); let duration = Duration::from_secs_f64(bytes as f64 / limit as f64); *next = start + duration; start.saturating_duration_since(now) };
    if wait.is_zero() { return !cancel.is_cancelled(); }
    tokio::select! { _ = cancel.cancelled() => false, _ = tokio::time::sleep(wait) => true }
}

fn build_http_client(http1_only: bool) -> Result<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(25))
        .read_timeout(Duration::from_secs(60))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(32)
        .tcp_nodelay(true)
        .user_agent("TarikDownloader/0.3.0")
        .redirect(reqwest::redirect::Policy::limited(20));
    if let Some(proxy) = GLOBAL_PROXY.lock().clone() { builder = builder.proxy(reqwest::Proxy::all(proxy)?); }
    let builder = if http1_only { builder.http1_only() } else { builder };
    Ok(builder.build()?)
}

fn client() -> Result<(Client, Client)> {
    Ok((build_http_client(false)?, build_http_client(true)?))
}

async fn send_get(
    primary: &Client,
    http1_fallback: &Client,
    url: &str,
    request_headers: &HeaderMap,
    range: Option<&str>,
    if_range: Option<&str>,
) -> Result<Response> {
    let mut failures = Vec::new();
    for (http_client, label) in [(primary, "primary protocol"), (http1_fallback, "alternate protocol")] {
        for attempt in 0..2 {
            let mut request = http_client
                .get(url)
                .headers(request_headers.clone())
                .header(ACCEPT, "*/*")
                .header(ACCEPT_ENCODING, "identity");
            if let Some(value) = range { request = request.header(RANGE, value); }
            if let Some(value) = if_range { request = request.header(reqwest::header::IF_RANGE, value); }
            let started = Instant::now();
            match request.send().await {
                Ok(response) => {
                    tune_host(url, response.status().as_u16(), started.elapsed());
                    return Ok(response)
                },
                Err(error) => {
                    failures.push(format!("{label}, attempt {}: {:?}", attempt + 1, error.without_url()));
                    if attempt == 0 { tokio::time::sleep(Duration::from_millis(350)).await; }
                }
            }
        }
    }
    Err(anyhow!("Unable to download from {url}. The request failed after automatic redirects (up to 20 hops), retries, and an HTTP/1.1 fallback. Check DNS, TLS, firewall, VPN or proxy settings. Details: {}", failures.join(" | ")))
}
fn headers(pairs: &[HeaderPair]) -> Result<HeaderMap> {
    let mut h = HeaderMap::new();
    for p in pairs { h.insert(HeaderName::from_bytes(p.name.as_bytes())?, HeaderValue::from_str(&p.value)?); }
    Ok(h)
}
fn safe_name(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() { "download.bin".into() } else { trimmed.into() }
}
fn infer_media_type(parsed: &url::Url) -> Option<String> {
    let path = parsed.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") { Some("hls".into()) }
    else if path.ends_with(".mpd") { Some("dash".into()) }
    else { None }
}
fn name_from_url(url: &str) -> String {
    let parsed = match url::Url::parse(url) { Ok(value) => value, Err(_) => return "download.bin".into() };
    let path_name = parsed.path_segments().and_then(|mut parts| parts.next_back())
        .map(|s| percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned())
        .filter(|s| !s.trim().is_empty());
    let query_name = parsed.query_pairs().find_map(|(key, value)| {
        if ["filename", "file", "name", "download"].contains(&key.to_ascii_lowercase().as_str()) && !value.trim().is_empty() { Some(value.into_owned()) } else { None }
    });
    query_name.or(path_name).map(|s| safe_name(&s)).unwrap_or_else(|| "download.bin".into())
}


fn category_for_name(name: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" => "Archives",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "mpeg" | "mpg" | "m4v" | "3gp" => "Video",
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "opus" | "wma" => "Audio",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "epub" | "odt" | "ods" | "rtf" => "Documents",
        "exe" | "msi" | "msix" | "deb" | "rpm" | "appimage" | "dmg" | "apk" | "pkg" => "Software",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "ico" | "heic" => "Images",
        "html" | "htm" | "css" | "js" | "ts" | "json" | "xml" | "csv" | "yaml" | "yml" | "py" | "rs" | "c" | "cpp" | "h" => "Code",
        _ => "Other",
    }.into()
}

async fn category_for_download(pool: &SqlitePool, name: &str, media_type: Option<&str>) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let rules: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='category_rules'").fetch_optional(pool).await.ok().flatten();
    if let Some(rules) = rules {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&rules) {
            if let Some(category) = map.get(&ext).filter(|v| !v.trim().is_empty()) { return category.clone(); }
        }
    }
    match media_type {
        Some("hls") | Some("dash") | Some("video") => "Video".into(),
        Some("audio") => "Audio".into(),
        _ => category_for_name(name),
    }
}


pub async fn diagnostic_check() -> Result<String> {
    let (primary, fallback) = client()?;
    let response = send_get(&primary, &fallback, "https://example.com/", &HeaderMap::new(), None, None).await?;
    if response.status().is_success() { Ok(format!("HTTPS request succeeded ({})", response.status())) }
    else { Err(anyhow!("HTTP engine test returned {}", response.status())) }
}

pub async fn add(pool: &SqlitePool, input: AddDownload) -> Result<Download> {
    let parsed = url::Url::parse(&input.url).context("Invalid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") { return Err(anyhow!("Only HTTP and HTTPS URLs are supported")); }
    let requested_destination = input.destination.trim();
    if requested_destination.is_empty() { return Err(anyhow!("A destination folder is required")); }
    fs::create_dir_all(requested_destination).await.context("Could not create the selected download folder")?;
    let destination = fs::canonicalize(requested_destination).await
        .context("Could not resolve the selected download folder to an absolute path")?
        .to_string_lossy().into_owned();
    if let Some((existing_id, existing_name, existing_status)) = sqlx::query_as::<_, (String, String, String)>("SELECT id,file_name,status FROM downloads WHERE url=? AND status IN ('queued','downloading','paused') ORDER BY created_at DESC LIMIT 1").bind(&input.url).fetch_optional(pool).await? {
        return Err(anyhow!("This URL is already in your library as '{}' ({}, {}). Resume that download or remove it before adding another copy.", existing_name, existing_status, existing_id));
    }
    let id = Uuid::new_v4().to_string();
    let mut file_name = safe_name(input.file_name.as_deref().unwrap_or(&name_from_url(&input.url)));
    let media_type = input.media_type.or_else(|| infer_media_type(&parsed));
    if matches!(media_type.as_deref(), Some("hls") | Some("dash")) && !file_name.to_ascii_lowercase().ends_with(".mp4") {
        let stem = file_name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&file_name).to_string();
        file_name = format!("{stem}.mp4");
    } else if media_type.as_deref() == Some("video") && file_name.to_ascii_lowercase().ends_with(".bin") {
        let stem = file_name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&file_name).to_string();
        file_name = format!("{stem}.mp4");
    }
    let connections = input.connections.unwrap_or(16).clamp(1, 32) as i64;
    if let Some(checksum) = input.expected_sha256.as_deref() {
        let checksum = checksum.trim();
        if checksum.len() != 64 || !checksum.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(anyhow!("Expected SHA-256 must contain exactly 64 hexadecimal characters")); }
    }
    let method = input.method.unwrap_or_else(|| "GET".into()).to_uppercase();
    let allowed = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];
    if !allowed.contains(&method.as_str()) { return Err(anyhow!("Unsupported HTTP method")); }
    sqlx::query("INSERT INTO downloads(id,url,file_name,destination,status,connections,created_at,headers,method,body,segments,expected_sha256,media_type,scheduled_at,priority,category,video_stream,audio_stream,subtitle_stream,organize_by_category) VALUES(?,?,?,?,'queued',?,?,?,?,?,'[]',?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&input.url).bind(&file_name).bind(&destination).bind(connections)
        .bind(chrono::Utc::now().to_rfc3339()).bind(serde_json::to_string(&input.headers.unwrap_or_default())?)
        .bind(method).bind(input.body).bind(input.expected_sha256).bind(media_type.clone()).bind(input.scheduled_at).bind(input.priority.unwrap_or(0).clamp(-10, 10)).bind(category_for_download(pool, &file_name, media_type.as_deref()).await).bind(input.video_stream.map(i64::from)).bind(input.audio_stream.map(i64::from)).bind(input.subtitle_stream.map(i64::from)).bind(input.organize_by_category.unwrap_or(false)).execute(pool).await?;
    sqlx::query("INSERT INTO settings(key,value) VALUES('last_download_location',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(&destination).execute(pool).await?;
    sqlx::query_as::<_, Download>("SELECT id,url,file_name,destination,status,total_bytes,downloaded_bytes,speed,connections,error,created_at,sha256,priority,category,scheduled_at FROM downloads WHERE id=?")
        .bind(id).fetch_one(pool).await.map_err(Into::into)
}

pub async fn run(app: AppHandle, pool: SqlitePool, id: String, cancel: CancellationToken) -> Result<()> {
    let row: (String,String,String,i64,String,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<String>,Option<i64>,Option<i64>,Option<i64>,i64) = sqlx::query_as("SELECT url,destination,file_name,connections,method,headers,body,etag,last_modified,expected_sha256,media_type,video_stream,audio_stream,subtitle_stream,organize_by_category FROM downloads WHERE id=?")
        .bind(&id).fetch_one(&pool).await?;
    let (url,destination,file_name,connections,method,header_json,body,saved_etag,saved_modified,expected_sha256,media_type,video_stream,audio_stream,subtitle_stream,organize_by_category) = row;
    let custom_headers: Vec<HeaderPair> = serde_json::from_str(header_json.as_deref().unwrap_or("[]"))?;
    let custom_headers = headers(&custom_headers)?;
    let base_dir = PathBuf::from(&destination);
    let category: String = sqlx::query_scalar("SELECT COALESCE(category, 'Other') FROM downloads WHERE id=?").bind(&id).fetch_one(&pool).await?;
    let target_dir = if organize_by_category != 0 { base_dir.join(category) } else { base_dir };
    fs::create_dir_all(&target_dir).await?;
    let (client, http1_client) = client()?;
    let method = Method::from_bytes(method.as_bytes())?;
    let mut output_file_name = file_name.clone();
    if matches!(media_type.as_deref(), Some("hls") | Some("dash")) {
        let final_path = target_dir.join(&file_name);
        if !run_ffmpeg(&app, &pool, &id, &url, &final_path, &custom_headers, video_stream, audio_stream, subtitle_stream, &cancel).await? { return Ok(()); }
    } else {
    let mut fallback_response: Option<reqwest::Response> = None;
    let mut supports_ranges = false;
    let total: Option<u64>;
    let disposition_name: Option<String>;
    let mut response_etag: Option<String> = None;
    let mut response_modified: Option<String> = None;
    if method == Method::GET {
        let response = send_get(&http1_client, &client, &url, &custom_headers, Some("bytes=0-0"), None).await?;
        if response.status().as_u16() == 206 {
            supports_ranges = true;
            response_etag = response.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
            response_modified = response.headers().get(reqwest::header::LAST_MODIFIED).and_then(|v| v.to_str().ok()).map(str::to_owned);
            total = response.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()).and_then(|s| s.rsplit('/').next()).and_then(|s| s.parse::<u64>().ok());
            disposition_name = response.headers().get(CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()).and_then(parse_disposition);
            let _ = response.bytes().await?;
        } else if response.status().is_success() {
            response_etag = response.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
            response_modified = response.headers().get(reqwest::header::LAST_MODIFIED).and_then(|v| v.to_str().ok()).map(str::to_owned);
            total = response.content_length();
            disposition_name = response.headers().get(CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()).and_then(parse_disposition);
            fallback_response = Some(response);
        } else { return Err(anyhow!("Server returned {}", response.status())); }
    } else {
        let mut request = client.request(method.clone(), &url).headers(custom_headers.clone());
        if let Some(b) = &body { request = request.body(b.clone()); }
        let response = request.send().await.context(format!("Request failed for {url}. Check the server, internet connection, proxy and TLS settings."))?;
        if !response.status().is_success() { return Err(anyhow!("Server returned {}", response.status())); }
        total = response.content_length();
        disposition_name = response.headers().get(CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()).and_then(parse_disposition);
        fallback_response = Some(response);
    }
    let chosen_name = safe_name(&disposition_name.unwrap_or_else(|| file_name.clone()));
    output_file_name = chosen_name.clone();
    if supports_ranges && (((saved_etag.is_some() || response_etag.is_some()) && saved_etag != response_etag) || ((saved_modified.is_some() || response_modified.is_some()) && saved_modified != response_modified)) {
        let old_parts = target_dir.join(format!(".tarik-{}-parts", id));
        let _ = fs::remove_dir_all(old_parts).await;
        sqlx::query("UPDATE downloads SET downloaded_bytes=0,etag=?,last_modified=? WHERE id=?").bind(&response_etag).bind(&response_modified).bind(&id).execute(&pool).await?;
    } else {
        sqlx::query("UPDATE downloads SET etag=COALESCE(etag,?),last_modified=COALESCE(last_modified,?) WHERE id=?").bind(&response_etag).bind(&response_modified).bind(&id).execute(&pool).await?;
    }
    let final_path = target_dir.join(&chosen_name);
    if method != Method::GET || !supports_ranges || total.unwrap_or(0) < 2 {
        let tmp = final_path.with_extension("tdownload.tmp");
        let mut resume_at = if method == Method::GET { fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0) } else { 0 };
        sqlx::query("UPDATE downloads SET status='downloading',total_bytes=?,file_name=?,downloaded_bytes=?,error=NULL WHERE id=?").bind(total.unwrap_or(0) as i64).bind(&chosen_name).bind(resume_at as i64).bind(&id).execute(&pool).await?;
        let mut res = if resume_at > 0 {
            let range = format!("bytes={resume_at}-");
            let response = send_get(&http1_client, &client, &url, &custom_headers, Some(&range), saved_etag.as_deref().or(saved_modified.as_deref())).await?;
            if response.status().as_u16() == 206 {
                let expected_prefix = format!("bytes {resume_at}-");
                let actual = response.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()).unwrap_or("");
                if !actual.starts_with(&expected_prefix) { return Err(anyhow!("Server returned an invalid Content-Range while resuming: {actual}")); }
                response
            }
            else if response.status().is_success() { resume_at = 0; response }
            else { return Err(anyhow!("HTTP {} while resuming single-stream download", response.status())); }
        } else if let Some(response) = fallback_response { response }
        else {
            let mut req = client.request(method, &url).headers(custom_headers);
            if let Some(b) = body { req = req.body(b); }
            req.send().await.context(format!("Download request failed for {url}."))?
        };
        if !res.status().is_success() { return Err(anyhow!("HTTP {}", res.status())); }
        let file = if resume_at > 0 { fs::OpenOptions::new().create(true).append(true).open(&tmp).await? } else { fs::File::create(&tmp).await? };
        let mut file = BufWriter::with_capacity(1024 * 1024, file);
        let mut done = resume_at as i64;
        let mut last_done = 0i64;
        let mut last_update = Instant::now();
        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => { let _ = file.flush().await; sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?").bind(&id).execute(&pool).await?; emit(&app,&pool,&id).await; return Ok(()) },
                result = tokio::time::timeout(Duration::from_secs(45), res.chunk()) => match result {
                    Ok(chunk) => chunk?,
                    Err(_) => { file.flush().await?; return Err(anyhow!("Network stalled: the server sent no data for 45 seconds. The transfer was stopped safely; retry to resume from the last saved byte.")); }
                }
            };
            let Some(chunk) = next_chunk else { break };
            if !throttle(chunk.len(), &cancel).await { let _ = file.flush().await; sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?").bind(&id).execute(&pool).await?; emit(&app,&pool,&id).await; return Ok(()); }
            let write_started = Instant::now();
            file.write_all(&chunk).await.map_err(|e| anyhow!("Disk write failed: {e}"))?;
            if write_started.elapsed() > Duration::from_secs(2) { let _ = sqlx::query("UPDATE downloads SET error=? WHERE id=?").bind("Disk bottleneck: writing to the destination is unusually slow.").bind(&id).execute(&pool).await; }
            done += chunk.len() as i64;
            if last_update.elapsed() >= Duration::from_millis(300) {
                let elapsed = last_update.elapsed().as_secs_f64().max(0.001);
                let speed = ((done - last_done).max(0) as f64 / elapsed) as i64;
                sqlx::query("UPDATE downloads SET downloaded_bytes=?,speed=? WHERE id=?").bind(done).bind(speed).bind(&id).execute(&pool).await?;
                emit(&app, &pool, &id).await;
                last_done = done;
                last_update = Instant::now();
            }
        }
        file.flush().await?; drop(file); fs::rename(tmp, &final_path).await?;
    } else {
        let total = total.unwrap();
        let count = (host_connection_limit(&url, connections as usize) as u64).min(total).max(1);
        let chunk = (total + count - 1) / count;
        let parts_dir = target_dir.join(format!(".tarik-{}-parts", id)); fs::create_dir_all(&parts_dir).await?;
        let mut existing_bytes = 0i64;
        for index in 0..count {
            let start = index * chunk; let end = (start + chunk - 1).min(total - 1);
            if let Ok(meta) = fs::metadata(parts_dir.join(format!("{index}.part"))).await {
                if meta.len() == end - start + 1 { existing_bytes += meta.len() as i64; }
            }
        }
        sqlx::query("UPDATE downloads SET status='downloading',total_bytes=?,file_name=?,downloaded_bytes=?,error=NULL WHERE id=?").bind(total as i64).bind(&chosen_name).bind(existing_bytes).bind(&id).execute(&pool).await?;
        let semaphore = Arc::new(Semaphore::new(count as usize));
        let host_gate = host_semaphore(&url);
        let jobs = (0..count).map(|index| {
            let start = index * chunk; let end = (start + chunk - 1).min(total - 1);
            let part = parts_dir.join(format!("{}.part", index));
            (index, start, end, part)
        }).collect::<Vec<_>>();
        let pool2 = pool.clone(); let app2 = app.clone(); let cancel2 = cancel.clone(); let client2 = client.clone(); let url2 = url.clone(); let headers2 = custom_headers.clone();
        let etag_for_jobs = response_etag.clone(); let modified_for_jobs = response_modified.clone();
        let received_total = Arc::new(AtomicU64::new(0)); let last_update = Arc::new(Mutex::new((Instant::now(), 0u64)));
        let results = stream::iter(jobs.into_iter().map(|(index,start,end,part)| {
            let permit = semaphore.clone(); let host_permit = host_gate.clone(); let c = client2.clone(); let cf = http1_client.clone(); let u = url2.clone(); let h = headers2.clone(); let p = pool2.clone(); let a = app2.clone(); let token = cancel2.clone(); let etag = etag_for_jobs.clone(); let modified = modified_for_jobs.clone(); let received = received_total.clone(); let download_id = id.clone(); let update_clock = last_update.clone();
            async move {
                if fs::metadata(&part).await.map(|m| m.len() == end-start+1).unwrap_or(false) { return Ok::<(), anyhow::Error>(()); }
                let _permit = permit.acquire().await?;
                let _host_permit = host_permit.acquire().await?;
                if token.is_cancelled() { return Ok(()); }
                let mut last_error = None;
                for attempt in 0..4 {
                    if token.is_cancelled() { return Ok(()); }
                    let result = async {
                        let if_range = etag.as_deref().or(modified.as_deref());
                        let range_header = format!("bytes={start}-{end}");
                        let mut response = send_get(&cf, &c, &u, &h, Some(&range_header), if_range).await?;
                        if response.status().as_u16() != 206 { return Err(anyhow!("Range {index}: server returned {}, expected 206", response.status())); }
                        let expected_range = format!("bytes {start}-{end}/{total}");
                        let actual_range = response.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()).unwrap_or("");
                        if actual_range != expected_range { return Err(anyhow!("Range {index}: server returned unexpected Content-Range {actual_range}")); }
                        let tmp = part.with_extension("part.tmp"); let raw_file = fs::File::create(&tmp).await?; let mut f = BufWriter::with_capacity(1024 * 1024, raw_file);
                        let mut bytes_written = 0u64;
                        loop {
                            let next_data = tokio::select! {
                                _ = token.cancelled() => { drop(f); let _ = fs::remove_file(&tmp).await; return Ok::<(), anyhow::Error>(()) },
                                result = tokio::time::timeout(Duration::from_secs(45), response.chunk()) => result.map_err(|_| anyhow!("Network stalled: no segment data received for 45 seconds"))??
                            };
                            let Some(data) = next_data else { break };
                            if !throttle(data.len(), &token).await { drop(f); let _ = fs::remove_file(&tmp).await; return Ok::<(), anyhow::Error>(()); }
                            let disk_started = Instant::now();
                            f.write_all(&data).await.map_err(|e| anyhow!("Disk write failed: {e}"))?;
                            if disk_started.elapsed() > Duration::from_secs(2) { let _ = sqlx::query("UPDATE downloads SET error=? WHERE id=?").bind("Disk bottleneck: writing download segments is unusually slow.").bind(&download_id).execute(&p).await; }
                            bytes_written += data.len() as u64;
                            let aggregate = received.fetch_add(data.len() as u64, Ordering::Relaxed) + data.len() as u64;
                            let sample = {
                                let mut clock = update_clock.lock();
                                let elapsed = clock.0.elapsed();
                                if elapsed >= Duration::from_millis(300) {
                                    let delta = aggregate.saturating_sub(clock.1);
                                    *clock = (Instant::now(), aggregate);
                                    Some((delta, elapsed.as_secs_f64().max(0.001)))
                                } else { None }
                            };
                            if let Some((delta, elapsed)) = sample {
                                let _ = sqlx::query("UPDATE downloads SET downloaded_bytes=?,speed=? WHERE id=?").bind(existing_bytes + aggregate as i64).bind((delta as f64 / elapsed) as i64).bind(&download_id).execute(&p).await;
                                emit(&a, &p, &download_id).await;
                            }
                        }
                        f.flush().await?; drop(f);
                        if bytes_written != end-start+1 { let _ = fs::remove_file(&tmp).await; return Err(anyhow!("Incomplete segment {index}: {bytes_written} bytes")); }
                        fs::rename(tmp, &part).await?;
                        Ok(())
                    }.await;
                    match result { Ok(()) => return Ok(()), Err(e) => { last_error = Some(e); if attempt < 3 { tokio::time::sleep(Duration::from_millis(500 * (1 << attempt))).await; } } }
                }
                Err(last_error.unwrap_or_else(|| anyhow!("Segment failed")))
            }
        })).buffer_unordered(count as usize).collect::<Vec<_>>().await;
        if cancel.is_cancelled() { sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?").bind(&id).execute(&pool).await?; emit(&app,&pool,&id).await; return Ok(()); }
        if let Some(error) = results.into_iter().find_map(|result| result.err()) { return Err(error); }
        let tmp = final_path.with_extension("tdownload.tmp"); let raw_output = fs::File::create(&tmp).await?; let mut output = BufWriter::with_capacity(1024 * 1024, raw_output);
        for index in 0..count {
            let part_file = fs::File::open(parts_dir.join(format!("{index}.part"))).await?;
            let mut part_reader = BufReader::with_capacity(1024 * 1024, part_file);
            tokio::io::copy(&mut part_reader, &mut output).await?;
        }
        output.flush().await?; drop(output); fs::rename(tmp, &final_path).await?; let _ = fs::remove_dir_all(parts_dir).await;
    }
    }
    let final_path = target_dir.join(&output_file_name);
    let mut file = fs::File::open(&final_path).await?;
    let mut hasher = sha2::Sha256::new(); let mut buffer = vec![0u8; 1024 * 1024];
    loop { let n = file.read(&mut buffer).await?; if n == 0 { break; } hasher.update(&buffer[..n]); }
    let digest = Some(hex::encode(hasher.finalize()));
    if let (Some(expected), Some(actual)) = (expected_sha256, digest.as_ref()) {
        let expected = expected.trim().to_ascii_lowercase();
        if expected != actual.to_ascii_lowercase() { return Err(anyhow!("SHA-256 mismatch: expected {}, got {}", expected, actual)); }
    }
    sqlx::query("UPDATE downloads SET status='completed',speed=0,sha256=?,downloaded_bytes=CASE WHEN total_bytes>0 THEN total_bytes ELSE downloaded_bytes END,error=NULL WHERE id=?").bind(digest).bind(&id).execute(&pool).await?;
    if let Ok(Some((file_name, category))) = sqlx::query_as::<_, (String, Option<String>)>("SELECT file_name,category FROM downloads WHERE id=?").bind(&id).fetch_optional(&pool).await {
        let _ = sqlx::query("INSERT INTO notifications(id,kind,title,message,created_at) VALUES(?,?,?,?,?)").bind(Uuid::new_v4().to_string()).bind("completed").bind("Download completed").bind(&file_name).bind(chrono::Utc::now().to_rfc3339()).execute(&pool).await;
        let _ = app.emit("download-notification", serde_json::json!({"kind":"completed","id":&id,"file_name":file_name,"category":category}));
    }
    emit(&app,&pool,&id).await;
    Ok(())
}

async fn run_ffmpeg(
    app: &AppHandle,
    pool: &SqlitePool,
    id: &str,
    url: &str,
    final_path: &std::path::Path,
    headers: &HeaderMap,
    video_stream: Option<i64>,
    audio_stream: Option<i64>,
    subtitle_stream: Option<i64>,
    cancel: &CancellationToken,
) -> Result<bool> {
    let extension = final_path.extension().and_then(|v| v.to_str()).unwrap_or("mp4");
    let temp_path = final_path.with_file_name(format!(".{}.{}.{}", id, Uuid::new_v4(), extension));
    sqlx::query("UPDATE downloads SET status='downloading',total_bytes=0,downloaded_bytes=0,speed=0,error=NULL WHERE id=?").bind(id).execute(pool).await?;
    emit(app, pool, id).await;
    let mut command = Command::new("ffmpeg");
    command.arg("-hide_banner").arg("-y").arg("-nostats")
        .arg("-progress").arg("pipe:1");
    let header_text = headers.iter().filter_map(|(name, value)| value.to_str().ok().map(|v| format!("{}: {}\r\n", name.as_str(), v))).collect::<String>();
    if !header_text.is_empty() { command.arg("-headers").arg(header_text); }
    command.arg("-i").arg(url);
    // Stream indices are ordinals within each media type (v/a/s), matching
    // FFmpeg's stream specifier syntax. Missing selections retain the default.
    command.arg("-map").arg(format!("0:v:{}?", video_stream.unwrap_or(0).max(0)));
    command.arg("-map").arg(format!("0:a:{}?", audio_stream.unwrap_or(0).max(0)));
    command.arg("-map").arg(format!("0:s:{}?", subtitle_stream.unwrap_or(0).max(0)));
    command.arg("-map_metadata").arg("0")
        .arg("-c").arg("copy")
        .arg("-movflags").arg("+faststart")
        .arg(&temp_path)
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| anyhow!("Video streams (HLS/DASH) require FFmpeg. Install FFmpeg and add ffmpeg.exe to PATH, then restart Tarik's Downloader. Details: {e}"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("Could not read FFmpeg progress"))?;
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        if let Some(mut stream) = stderr { let mut bytes = Vec::new(); let _ = stream.read_to_end(&mut bytes).await; bytes } else { Vec::new() }
    });
    let mut lines = BufReader::new(stdout).lines();
    let mut downloaded = 0i64;
    let mut last_bytes = 0i64;
    let mut last_tick = Instant::now();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let _ = fs::remove_file(&temp_path).await;
                sqlx::query("UPDATE downloads SET status='paused',speed=0 WHERE id=?").bind(id).execute(pool).await?;
                emit(app, pool, id).await;
                return Ok(false);
            }
            line = lines.next_line() => {
                let Some(line) = line? else { break; };
                if let Some(value) = line.strip_prefix("total_size=").and_then(|v| v.parse::<i64>().ok()) { downloaded = value; }
                if line == "progress=continue" || line == "progress=end" {
                    let elapsed = last_tick.elapsed().as_secs_f64().max(0.001);
                    let speed = ((downloaded - last_bytes).max(0) as f64 / elapsed) as i64;
                    sqlx::query("UPDATE downloads SET status='downloading',downloaded_bytes=?,speed=?,error=NULL WHERE id=?").bind(downloaded).bind(speed).bind(id).execute(pool).await?;
                    emit(app, pool, id).await;
                    last_bytes = downloaded;
                    last_tick = Instant::now();
                }
            }
        }
    }
    let status = child.wait().await?;
    let stderr = stderr_task.await.unwrap_or_default();
    if !status.success() {
        let _ = fs::remove_file(&temp_path).await;
        let detail = String::from_utf8_lossy(&stderr);
        let detail = detail.chars().take(2500).collect::<String>();
        return Err(anyhow!("FFmpeg could not download or mux this stream (exit {status}). {}", if detail.is_empty() { "Check that the stream is not DRM-protected and that its URL is still valid.".into() } else { detail }));
    }
    fs::rename(temp_path, final_path).await?;
    Ok(true)
}

fn parse_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    for part in value.split(';').map(str::trim) {
        let Some((key, raw)) = part.split_once('=') else { continue; };
        let key = key.trim().to_ascii_lowercase();
        let raw = raw.trim().trim_matches('"');
        if key == "filename*" {
            let encoded = raw.split_once("''").map(|(_, value)| value).unwrap_or(raw);
            if let Some(decoded) = urlencoding_decode(encoded) { return Some(decoded); }
        } else if key == "filename" { plain = Some(raw.to_string()); }
    }
    plain
}
fn urlencoding_decode(s: &str) -> Option<String> { percent_encoding::percent_decode_str(s).decode_utf8().ok().map(|v| v.into_owned()) }
async fn emit(app: &AppHandle, pool: &SqlitePool, id: &str) {
    if let Ok(Some(row)) = sqlx::query_as::<_, Download>("SELECT id,url,file_name,destination,status,total_bytes,downloaded_bytes,speed,connections,error,created_at,sha256,priority,category,scheduled_at FROM downloads WHERE id=?").bind(id).fetch_optional(pool).await { let _ = app.emit("download-update", row); }
}
