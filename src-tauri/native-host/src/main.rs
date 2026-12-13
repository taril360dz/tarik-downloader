use std::{env, fs, io::{self, Read, Write}, path::PathBuf, thread, time::{Duration, Instant}};
use serde_json::{json, Value};

fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    { return PathBuf::from(env::var_os("APPDATA").unwrap_or_else(|| env::temp_dir().into_os_string())).join("com.tarik.downloader"); }
    #[cfg(target_os = "macos")]
    { return PathBuf::from(env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/com.tarik.downloader"); }
    #[cfg(target_os = "linux")]
    { return env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/share")).join("com.tarik.downloader"); }
}
fn read_message() -> io::Result<Option<Value>> {
    let mut stdin = io::stdin().lock(); let mut header = [0u8; 4];
    match stdin.read_exact(&mut header) { Ok(()) => {}, Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None), Err(e) => return Err(e) }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > 1024 * 1024 { return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid native message length")); }
    let mut data = vec![0; len]; stdin.read_exact(&mut data)?;
    serde_json::from_slice(&data).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
fn reply(value: Value) -> io::Result<()> {
    let data = serde_json::to_vec(&value).map_err(io::Error::other)?; let mut stdout = io::stdout().lock();
    stdout.write_all(&(data.len() as u32).to_le_bytes())?; stdout.write_all(&data)?; stdout.flush()
}
fn process(message: Value) -> io::Result<Value> {
    let kind = message.get("type").and_then(Value::as_str).unwrap_or("add_download");
    let request_id = message.get("request_id").and_then(Value::as_str).unwrap_or("");
    if request_id.is_empty() || request_id.len() > 80 || !request_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Ok(json!({"ok":false,"error":"Missing or invalid request ID"}));
    }
    let url = message.get("url").and_then(Value::as_str).unwrap_or("");
    if kind != "ping" && !(url.starts_with("https://") || url.starts_with("http://")) {
        return Ok(json!({"ok":false,"error":"Only HTTP and HTTPS links are accepted"}));
    }
    let root = app_data_dir();
    let requests = root.join("native-requests");
    let responses = root.join("native-responses");
    fs::create_dir_all(&requests)?;
    fs::create_dir_all(&responses)?;
    let request_path = requests.join(format!("{request_id}.json"));
    let response_path = responses.join(format!("{request_id}.json"));
    let bytes = serde_json::to_vec(&message).map_err(io::Error::other)?;
    let temp = request_path.with_extension("tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, &request_path)?;
    let deadline = Instant::now() + Duration::from_secs(if kind == "ping" { 5 } else { 20 });
    while Instant::now() < deadline {
        if response_path.exists() {
            let response = fs::read(&response_path).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(io::Error::other));
            let _ = fs::remove_file(&response_path);
            let _ = fs::remove_file(&request_path);
            return response;
        }
        thread::sleep(Duration::from_millis(80));
    }
    let _ = fs::remove_file(&request_path);
    Ok(json!({"ok":false,"error":"Tarik's Downloader did not acknowledge the request. Make sure the desktop app is running."}))
}
fn main() -> io::Result<()> {
    while let Some(message) = read_message()? {
        let result = process(message).unwrap_or_else(|error| json!({"ok":false,"error":format!("Native host error: {error}")}));
        reply(result)?;
    }
    Ok(())
}
