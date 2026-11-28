//! WeaveLab — native backend.
//!
//! Replaces `server.js`: every run spawns the locally installed DataWeave CLI (`dw run …`),
//! inputs are written to temp files (or read straight from a local path), and the output
//! is written by `dw -o` to a file so there is no payload size limit beyond disk and RAM.

mod secure;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Manager, RunEvent, State};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

const PREVIEW_BYTES_DEFAULT: u64 = 2 * 1024 * 1024;
const LOG_CAP: usize = 200_000;

struct AppState {
    dw: Mutex<String>,
    work: PathBuf,
    running: AtomicBool,
    cancel: Mutex<Option<oneshot::Sender<()>>>,
    last_output: Mutex<Option<PathBuf>>,
}

type CmdResult<T> = Result<T, String>;

// ---------- helpers ----------

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix('~') {
        if let Some(h) = home() {
            return h.join(rest.trim_start_matches(['/', '\\']));
        }
    }
    PathBuf::from(p)
}

/// Apps launched from Finder / Explorer get a minimal PATH, so add the usual install locations.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let mut extra: Vec<PathBuf> = vec![
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
        "/bin".into(),
    ];
    if let Some(h) = home() {
        extra.push(h.join(".dw/bin"));
        extra.push(h.join("bin"));
        extra.push(h.join(".local/bin"));
        extra.push(h.join("AppData\\Local\\dw\\bin"));
    }
    for d in extra {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

fn child_path_env() -> std::ffi::OsString {
    std::env::join_paths(search_dirs()).unwrap_or_default()
}

fn resolve_program(dw: &str) -> Option<PathBuf> {
    let candidates: Vec<String> = if cfg!(windows) {
        vec![dw.into(), format!("{dw}.exe"), format!("{dw}.cmd"), format!("{dw}.bat")]
    } else {
        vec![dw.into()]
    };
    if dw.contains('/') || dw.contains('\\') || dw.starts_with('~') {
        return candidates.iter().map(|c| expand_home(c)).find(|p| p.is_file());
    }
    for dir in search_dirs() {
        for c in &candidates {
            let p = dir.join(c);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn new_command(prog: &Path) -> Command {
    let mut cmd = Command::new(prog);
    cmd.env("PATH", child_path_env());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn ext_for(kind: &str) -> &'static str {
    match kind {
        "json" => ".json",
        "xml" => ".xml",
        "csv" => ".csv",
        "yaml" => ".yaml",
        "ndjson" => ".ndjson",
        "properties" => ".properties",
        "urlencoded" => ".urlencoded",
        "multipart" => ".multipart",
        "binary" => ".bin",
        _ => ".txt",
    }
}

fn safe_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn quote_arg(a: &str) -> String {
    if a.chars().any(char::is_whitespace) {
        serde_json::to_string(a).unwrap_or_else(|_| a.to_string())
    } else {
        a.to_string()
    }
}

// ---------- info / config ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    ok: bool,
    version: Option<String>,
    error: Option<String>,
    dw: String,
    resolved: Option<String>,
    work_dir: String,
    platform: &'static str,
    lock_dw: bool,
    path_hint: String,
    desktop: bool,
}

async fn probe(state: &AppState) -> Info {
    let dw = state.dw.lock().unwrap().clone();
    let base = |ok, version, error, resolved: Option<&PathBuf>| Info {
        ok,
        version,
        error,
        dw: dw.clone(),
        resolved: resolved.map(|p| p.display().to_string()),
        work_dir: state.work.display().to_string(),
        platform: std::env::consts::OS,
        lock_dw: false,
        path_hint: home()
            .map(|h| h.join("data").join("huge-file.json").display().to_string())
            .unwrap_or_default(),
        desktop: true,
    };
    let Some(prog) = resolve_program(&dw) else {
        return base(
            false,
            None,
            Some(format!("DataWeave CLI not found: \"{dw}\". Install it or set the full path in Settings.")),
            None,
        );
    };
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        new_command(&prog).arg("--version").stdin(Stdio::null()).output(),
    )
    .await;
    match out {
        Ok(Ok(o)) => {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let version = text.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("unknown").to_string();
            base(true, Some(version), None, Some(&prog))
        }
        Ok(Err(e)) => base(false, None, Some(format!("Could not start {}: {e}", prog.display())), Some(&prog)),
        Err(_) => base(false, None, Some(format!("{} --version timed out", prog.display())), Some(&prog)),
    }
}

#[tauri::command]
async fn info(state: State<'_, AppState>) -> CmdResult<Info> {
    Ok(probe(&state).await)
}

#[tauri::command]
async fn set_dw(state: State<'_, AppState>, dw: String) -> CmdResult<Info> {
    let dw = dw.trim();
    *state.dw.lock().unwrap() = if dw.is_empty() { "dw".into() } else { dw.to_string() };
    Ok(probe(&state).await)
}

// ---------- inputs ----------

#[tauri::command]
async fn write_input(state: State<'_, AppState>, name: String, kind: String, content: String) -> CmdResult<u64> {
    if !safe_name(&name) {
        return Err("Invalid input name".into());
    }
    let dir = state.work.join("inputs");
    if let Ok(mut rd) = tokio::fs::read_dir(&dir).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            if e.file_name().to_string_lossy().starts_with(&format!("{name}.")) {
                let _ = tokio::fs::remove_file(e.path()).await;
            }
        }
    }
    let file = dir.join(format!("{name}{}", ext_for(&kind)));
    tokio::fs::write(&file, content.as_bytes()).await.map_err(|e| e.to_string())?;
    Ok(content.len() as u64)
}

// ---------- run ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunInput {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    source: String,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRequest {
    script: String,
    inputs: Vec<RunInput>,
    #[serde(default)]
    params: BTreeMap<String, String>,
    module_path: Option<String>,
    timeout_sec: Option<f64>,
    preview_bytes: Option<f64>,
}

#[derive(Serialize)]
struct Preview {
    size: u64,
    text: String,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunResponse {
    ok: bool,
    error: Option<String>,
    log: String,
    ms: u128,
    exit_code: Option<i32>,
    cmd: String,
    output: Option<Preview>,
}

async fn read_preview(file: &Path, max: u64) -> std::io::Result<Preview> {
    let size = tokio::fs::metadata(file).await?.len();
    let mut f = tokio::fs::File::open(file).await?;
    let len = size.min(max) as usize;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).await?;
    Ok(Preview { size, text: String::from_utf8_lossy(&buf).into_owned(), truncated: size > max })
}

fn spawn_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    r: Option<R>,
    log: Arc<Mutex<Vec<u8>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Some(mut r) = r else { return };
        let mut buf = [0u8; 8192];
        while let Ok(n) = r.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut l = log.lock().unwrap();
            if l.len() < LOG_CAP {
                l.extend_from_slice(&buf[..n]);
            }
        }
    })
}

/// Clears the running flag even if the run returns early.
struct RunGuard<'a>(&'a AppState);
impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.0.cancel.lock().unwrap().take();
        self.0.running.store(false, Ordering::SeqCst);
    }
}

#[tauri::command]
async fn run_script(state: State<'_, AppState>, req: RunRequest) -> CmdResult<RunResponse> {
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("A script is already running. Cancel it first.".into());
    }
    let _guard = RunGuard(&state);
    let work = &state.work;

    let script_file = work.join("script.dwl");
    tokio::fs::write(&script_file, req.script.as_bytes()).await.map_err(|e| e.to_string())?;
    let out_file = work.join("output.out");
    let _ = tokio::fs::remove_file(&out_file).await;

    let mut args: Vec<String> = vec!["run".into()];
    for inp in &req.inputs {
        if !safe_name(&inp.name) {
            return Err(format!("Invalid input name \"{}\"", inp.name));
        }
        let file = if inp.source == "path" {
            let p = expand_home(inp.path.as_deref().unwrap_or("").trim());
            let p = if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_default().join(p) };
            if std::fs::File::open(&p).is_err() {
                return Err(format!("Cannot read file for input \"{}\": {}", inp.name, p.display()));
            }
            p
        } else {
            let p = work.join("inputs").join(format!("{}{}", inp.name, ext_for(&inp.kind)));
            if !p.exists() {
                let _ = tokio::fs::write(&p, b"").await;
            }
            p
        };
        args.push("-i".into());
        args.push(format!("{}={}", inp.name, file.display()));
    }
    for (k, v) in &req.params {
        if !k.is_empty() {
            args.push("-p".into());
            args.push(format!("{k}={v}"));
        }
    }
    if let Some(mp) = req.module_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--path".into());
        args.push(expand_home(mp).display().to_string());
    }
    args.push("-o".into());
    args.push(out_file.display().to_string());
    args.push("-f".into());
    args.push(script_file.display().to_string());

    let dw = state.dw.lock().unwrap().clone();
    let timeout = Duration::from_secs_f64(req.timeout_sec.filter(|t| *t >= 1.0).unwrap_or(300.0));
    let preview_bytes = req.preview_bytes.filter(|b| *b > 0.0).map(|b| b as u64).unwrap_or(PREVIEW_BYTES_DEFAULT);
    let started = Instant::now();
    let cmd_line = std::iter::once(dw.as_str())
        .chain(args.iter().map(String::as_str))
        .map(quote_arg)
        .collect::<Vec<_>>()
        .join(" ");

    let fail = |error: String| RunResponse {
        ok: false,
        error: Some(error),
        log: String::new(),
        ms: started.elapsed().as_millis(),
        exit_code: None,
        cmd: cmd_line.clone(),
        output: None,
    };

    let Some(prog) = resolve_program(&dw) else {
        return Ok(fail(format!("DataWeave CLI not found: \"{dw}\"")));
    };
    let mut child = match new_command(&prog)
        .args(&args)
        .current_dir(work)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Ok(fail(e.to_string())),
    };

    let log = Arc::new(Mutex::new(Vec::<u8>::new()));
    let r1 = spawn_reader(child.stdout.take(), log.clone());
    let r2 = spawn_reader(child.stderr.take(), log.clone());

    let (tx, rx) = oneshot::channel::<()>();
    *state.cancel.lock().unwrap() = Some(tx);

    enum End {
        Exit(std::io::Result<std::process::ExitStatus>),
        Timeout,
        Cancelled,
    }
    let end = tokio::select! {
        s = child.wait() => End::Exit(s),
        _ = tokio::time::sleep(timeout) => End::Timeout,
        _ = rx => End::Cancelled,
    };
    if !matches!(end, End::Exit(_)) {
        let _ = child.kill().await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        let _ = r1.await;
        let _ = r2.await;
    })
    .await;

    let ms = started.elapsed().as_millis();
    let log_text = String::from_utf8_lossy(&log.lock().unwrap()).trim().to_string();
    let preview = read_preview(&out_file, preview_bytes).await.ok();
    *state.last_output.lock().unwrap() = preview.as_ref().map(|_| out_file.clone());

    let (ok, error, exit_code) = match end {
        End::Timeout => (false, Some(format!("Timed out after {}s", timeout.as_secs())), None),
        End::Cancelled => (false, Some("Cancelled".to_string()), None),
        End::Exit(Err(e)) => (false, Some(e.to_string()), None),
        End::Exit(Ok(status)) => {
            let code = status.code();
            if status.success() {
                (true, None, code)
            } else if code.is_none() {
                (false, Some("Cancelled (killed by a signal)".to_string()), None)
            } else if log_text.is_empty() {
                (false, Some(format!("dw exited with code {}", code.unwrap_or(-1))), code)
            } else {
                (false, Some(log_text.clone()), code)
            }
        }
    };
    Ok(RunResponse { ok, error, log: if ok { log_text } else { String::new() }, ms, exit_code, cmd: cmd_line, output: preview })
}

#[tauri::command]
fn cancel(state: State<'_, AppState>) {
    if let Some(tx) = state.cancel.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

// ---------- output & files ----------

fn last_output(state: &AppState) -> CmdResult<PathBuf> {
    state.last_output.lock().unwrap().clone().ok_or_else(|| "No output yet".to_string())
}

#[tauri::command]
async fn read_output(state: State<'_, AppState>) -> CmdResult<String> {
    let f = last_output(&state)?;
    let bytes = tokio::fs::read(&f).await.map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[tauri::command]
async fn save_output(state: State<'_, AppState>, dest: String) -> CmdResult<u64> {
    let f = last_output(&state)?;
    tokio::fs::copy(&f, expand_home(&dest)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn file_size(path: String) -> CmdResult<u64> {
    Ok(tokio::fs::metadata(expand_home(&path)).await.map_err(|e| e.to_string())?.len())
}

#[tauri::command]
async fn read_text_file(path: String) -> CmdResult<String> {
    let bytes = tokio::fs::read(expand_home(&path)).await.map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[tauri::command]
async fn write_text_file(path: String, content: String) -> CmdResult<()> {
    tokio::fs::write(expand_home(&path), content.as_bytes()).await.map_err(|e| e.to_string())
}

// ---------- secure properties ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecureRequest {
    #[serde(flatten)]
    options: secure::Options,
    /// "encrypt" | "decrypt"
    operation: String,
    /// "value" | "yaml" | "properties" | "text"
    format: String,
    input: String,
}

/// Encrypts or decrypts pasted text the way MuleSoft's Secure Properties Tool does.
#[tauri::command]
fn secure_properties(req: SecureRequest) -> CmdResult<secure::Outcome> {
    let encrypt = match req.operation.as_str() {
        "encrypt" => true,
        "decrypt" => false,
        other => return Err(format!("Unknown operation \"{other}\"")),
    };
    let o = &req.options;
    let single = |text: String| secure::Outcome { output: text, changed: 1, ..Default::default() };
    match req.format.as_str() {
        "value" => {
            let input = req.input.trim_end_matches(['\r', '\n']);
            if encrypt {
                secure::encrypt_value(o, input).map(|v| single(format!("![{v}]")))
            } else {
                secure::decrypt_value(o, input).map(single)
            }
        }
        "text" => if encrypt { secure::encrypt_value(o, &req.input) } else { secure::decrypt_value(o, &req.input) }.map(single),
        "yaml" => secure::yaml(o, &req.input, encrypt),
        "properties" => secure::properties(o, &req.input, encrypt),
        other => Err(format!("Unknown format \"{other}\"")),
    }
}

// ---------- app ----------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let tag: u32 = std::process::id() ^ (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0));
    let work = std::env::temp_dir().join("weavelab").join(format!("{tag:08x}"));
    std::fs::create_dir_all(work.join("inputs")).expect("cannot create temp dir");
    let initial_dw = std::env::var("DW_CLI").unwrap_or_else(|_| "dw".into());

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            dw: Mutex::new(initial_dw),
            work,
            running: AtomicBool::new(false),
            cancel: Mutex::new(None),
            last_output: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            info,
            set_dw,
            write_input,
            run_script,
            cancel,
            read_output,
            save_output,
            file_size,
            read_text_file,
            write_text_file,
            secure_properties
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            let state = handle.state::<AppState>();
            if let Some(tx) = state.cancel.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let _ = std::fs::remove_dir_all(&state.work);
        }
    });
}
