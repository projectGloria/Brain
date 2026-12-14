//! Native, zero-AI-token release runner for projectGloria repositories.
//! Executes preflight checks, bumps version manifests & lockfiles, validates
//! `gloria.toml` locally, commits & pushes to `main`, dispatches `release.yml`,
//! streams `gh run watch`, and reports the live GitHub Release URL & assets.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

use crate::brain_core::{read_utf8, write_utf8_no_bom};
use crate::clis;

pub const EVENT_STEP: &str = "release-step";
pub const EVENT_LOG: &str = "release-log";
pub const EVENT_DONE: &str = "release-done";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const SHORT_TIMEOUT: Duration = Duration::from_secs(30);
const LOCKFILE_TIMEOUT: Duration = Duration::from_secs(90);
const STREAM_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const WATCH_TIMEOUT: Duration = Duration::from_secs(90 * 60);
const TEMPLATE_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseVersionFile {
    pub path: String,
    pub version: String,
    pub matches_primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleasePreflight {
    pub repo_name: String,
    pub repo_path: String,
    pub current_version: Option<String>,
    pub suggested_version: String,
    pub version_files: Vec<ReleaseVersionFile>,
    pub git_branch: Option<String>,
    pub dirty_files: Vec<String>,
    pub last_release: Option<String>,
    pub existing_tags: Vec<String>,
    /// "ready" | "custom" | "missing"
    pub workflow_status: String,
    pub has_gloria_toml: bool,
    pub is_gloria_setup: bool,
    pub gh_available: bool,
    pub dev_self_release: bool,
    pub has_check_bat: bool,
    pub needs_bootstrap: bool,
    pub bootstrap_plan: Vec<String>,
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseRequest {
    pub run_id: String,
    pub repo_path: String,
    pub version: String,
    pub note: Option<String>,
    #[serde(default)]
    pub run_local_check: bool,
    #[serde(default)]
    pub retry_same_version: bool,
    #[serde(default)]
    pub pre_fix: Option<String>,
    /// Wait for the GitHub Actions run to finish (UI and `brain release --watch`).
    #[serde(default = "default_true")]
    pub watch: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ReleaseFailureDiagnosis {
    pub category: String,
    pub summary: String,
    pub location: Option<String>,
    pub fix_action: Option<String>,
    pub fix_label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseStarted {
    pub run_id: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StepEvent<'a> {
    run_id: &'a str,
    step_id: &'a str,
    status: &'a str,
    detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct LogEvent<'a> {
    run_id: &'a str,
    /// "out" | "err" | "info"
    stream: &'a str,
    text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseOutcome {
    pub run_id: String,
    pub repo_path: String,
    pub ok: bool,
    pub cancelled: bool,
    pub old_version: Option<String>,
    pub new_version: String,
    pub workflow_run_id: Option<u64>,
    pub run_url: Option<String>,
    pub release_url: Option<String>,
    pub assets: Vec<String>,
    pub error: Option<String>,
    pub diagnosis: Option<ReleaseFailureDiagnosis>,
}

/// Where a release run reports progress: the Tauri UI (events) or the CLI (stdout).
pub trait ReleaseSink: Send + Sync {
    fn step(&self, run_id: &str, step_id: &str, status: &str, detail: Option<String>);
    fn step_with_url(
        &self,
        run_id: &str,
        step_id: &str,
        status: &str,
        detail: Option<String>,
        _run_url: Option<String>,
    ) {
        self.step(run_id, step_id, status, detail);
    }
    fn log(&self, run_id: &str, stream: &str, text: String);
    fn done(&self, outcome: &ReleaseOutcome);
}

pub type Sink = Arc<dyn ReleaseSink>;

struct TauriSink(AppHandle);

impl ReleaseSink for TauriSink {
    fn step(&self, run_id: &str, step_id: &str, status: &str, detail: Option<String>) {
        self.step_with_url(run_id, step_id, status, detail, None);
    }
    fn step_with_url(
        &self,
        run_id: &str,
        step_id: &str,
        status: &str,
        detail: Option<String>,
        run_url: Option<String>,
    ) {
        let _ = self.0.emit(
            EVENT_STEP,
            StepEvent {
                run_id,
                step_id,
                status,
                detail,
                run_url,
            },
        );
    }
    fn log(&self, run_id: &str, stream: &str, text: String) {
        let _ = self.0.emit(EVENT_LOG, LogEvent { run_id, stream, text });
    }
    fn done(&self, outcome: &ReleaseOutcome) {
        let _ = self.0.emit(EVENT_DONE, outcome);
    }
}

struct ReleaseHandle {
    repo_key: String,
    current_pid: Arc<Mutex<Option<u32>>>,
    cancelled: Arc<AtomicBool>,
}

pub(crate) struct CancelState<'a> {
    current_pid: &'a Arc<Mutex<Option<u32>>>,
    cancelled: &'a Arc<AtomicBool>,
}

fn running() -> &'static Mutex<HashMap<String, ReleaseHandle>> {
    static RUNS: OnceLock<Mutex<HashMap<String, ReleaseHandle>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn repo_guard_key(repo: &Path) -> String {
    crate::brain_core::normalize_path(repo).to_ascii_lowercase()
}

fn register_release(
    run_id: &str,
    repo: &Path,
    current_pid: Arc<Mutex<Option<u32>>>,
    cancelled: Arc<AtomicBool>,
) -> Result<(), String> {
    let repo_key = repo_guard_key(repo);
    let mut map = running().lock().unwrap_or_else(|e| e.into_inner());
    if map.contains_key(run_id) {
        return Err(format!("Release run '{run_id}' is already active."));
    }
    if map.values().any(|h| h.repo_key == repo_key) {
        return Err(format!(
            "A release is already in progress for '{}'. Wait for it to finish or cancel it first.",
            repo.display()
        ));
    }
    map.insert(
        run_id.to_string(),
        ReleaseHandle {
            repo_key,
            current_pid,
            cancelled,
        },
    );
    Ok(())
}

fn emit_step(
    app: &Sink,
    run_id: &str,
    step_id: &str,
    status: &str,
    detail: Option<String>,
    run_url: Option<&str>,
) {
    app.step_with_url(
        run_id,
        step_id,
        status,
        detail,
        run_url.map(str::to_string),
    );
}

fn emit_log(app: &Sink, run_id: &str, stream: &'static str, text: String) {
    app.log(run_id, stream, text);
}

fn build_cmd(program: &str, args: &[&str], cwd: &Path) -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let is_cmd_shim = program.eq_ignore_ascii_case("npm") || program.eq_ignore_ascii_case("npx");
        if is_cmd_shim {
            let mut c = Command::new("cmd.exe");
            c.arg("/D").arg("/C").arg(program);
            c.args(args);
            c
        } else {
            let mut c = Command::new(program);
            c.args(args);
            c
        }
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(program);
        c.args(args);
        c
    };

    cmd.current_dir(cwd)
        .env("CI", "true")
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .stdin(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    cmd
}

type RawCapture = (Option<i32>, Vec<u8>, Vec<u8>, bool);

fn run_capture_raw_in_dir(
    cwd: &Path,
    program: &str,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&CancelState<'_>>,
) -> Result<RawCapture, String> {
    if cancel.is_some_and(|c| c.cancelled.load(Ordering::Relaxed)) {
        return Err("Cancelled.".to_string());
    }
    let mut cmd = build_cmd(program, args, cwd);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start '{program}': {e}"))?;

    if let Some(c) = cancel {
        *c.current_pid.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id());
    }

    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();

    let out_t = std::thread::spawn(move || {
        out_pipe
            .map(|p| clis::read_capped(p, MAX_CAPTURE_BYTES))
            .unwrap_or_default()
    });
    let err_t = std::thread::spawn(move || {
        err_pipe
            .map(|p| clis::read_capped(p, MAX_CAPTURE_BYTES))
            .unwrap_or_default()
    });

    let start = Instant::now();
    let mut timed_out = false;
    let mut was_cancelled = false;
    let wait_res = loop {
        if cancel.is_some_and(|c| c.cancelled.load(Ordering::Relaxed)) {
            was_cancelled = true;
            let _ = clis::kill_tree(child.id());
            let _ = child.wait();
            break Ok(None);
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(Some(s)),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = clis::kill_tree(child.id());
                    break Ok(child.wait().ok());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = clis::kill_tree(child.id());
                let _ = child.wait();
                break Err(format!("Failed waiting for '{program}': {e}"));
            }
        }
    };

    if let Some(c) = cancel {
        *c.current_pid.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();

    if was_cancelled || cancel.is_some_and(|c| c.cancelled.load(Ordering::Relaxed)) {
        return Err("Cancelled.".to_string());
    }
    let status = wait_res?;
    Ok((status.and_then(|s| s.code()), stdout, stderr, timed_out))
}

fn run_capture_in_dir_c(
    cwd: &Path,
    program: &str,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&CancelState<'_>>,
) -> Result<(Option<i32>, String, String, bool), String> {
    let (code, out, err, timed_out) = run_capture_raw_in_dir(cwd, program, args, timeout, cancel)?;
    Ok((code, clis::clean_output(&out), clis::clean_output(&err), timed_out))
}

fn run_capture_in_dir(
    cwd: &Path,
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(Option<i32>, String, String, bool), String> {
    run_capture_in_dir_c(cwd, program, args, timeout, None)
}

pub fn clean_log_line(raw: &str) -> String {
    static CARET_ANSI: OnceLock<Regex> = OnceLock::new();
    let re = CARET_ANSI.get_or_init(|| {
        Regex::new(r"\^\[\[[0-9;?]*[A-Za-z]").expect("valid caret ansi regex")
    });
    re.replace_all(raw, "").into_owned()
}

fn push_recent(recent: &Arc<Mutex<Vec<String>>>, line: &str) {
    let mut buf = recent.lock().unwrap_or_else(|e| e.into_inner());
    buf.push(line.to_string());
    if buf.len() > 200 {
        let drain = buf.len() - 200;
        buf.drain(0..drain);
    }
}

fn pump_stream<R: Read + Send + 'static>(
    app: Sink,
    run_id: String,
    pipe: R,
    stream: &'static str,
    recent: Arc<Mutex<Vec<String>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = clean_log_line(&clis::clean_output(&buf));
            if line.trim().is_empty() {
                continue;
            }
            for l in line.split('\n') {
                if !l.trim().is_empty() {
                    push_recent(&recent, l);
                    emit_log(&app, &run_id, stream, l.to_string());
                }
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn run_streaming(
    app: &Sink,
    run_id: &str,
    current_pid: &Arc<Mutex<Option<u32>>>,
    cancelled: &Arc<AtomicBool>,
    recent: &Arc<Mutex<Vec<String>>>,
    cwd: &Path,
    program: &str,
    args: &[&str],
) -> Result<i32, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Err("Cancelled.".to_string());
    }
    emit_log(app, run_id, "info", format!("$ {program} {}", args.join(" ")));

    let mut cmd = build_cmd(program, args, cwd);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start '{program}': {e}"))?;

    *current_pid.lock().unwrap_or_else(|e| e.into_inner()) = Some(child.id());

    let out_t = child
        .stdout
        .take()
        .map(|p| pump_stream(app.clone(), run_id.to_string(), p, "out", recent.clone()));
    let err_t = child
        .stderr
        .take()
        .map(|p| pump_stream(app.clone(), run_id.to_string(), p, "err", recent.clone()));

    let is_watch = program == "gh" && args.first() == Some(&"run") && args.get(1) == Some(&"watch");
    let timeout = if is_watch { WATCH_TIMEOUT } else { STREAM_TIMEOUT };
    let start = Instant::now();
    let mut timed_out = false;
    let mut was_cancelled = false;
    let status = loop {
        if cancelled.load(Ordering::Relaxed) {
            was_cancelled = true;
            let _ = clis::kill_tree(child.id());
            break child.wait().map_err(|e| format!("Failed waiting for '{program}': {e}"));
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    let _ = clis::kill_tree(child.id());
                    break child.wait().map_err(|e| format!("Failed waiting for '{program}': {e}"));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                let _ = clis::kill_tree(child.id());
                let _ = child.wait();
                break Err(format!("Failed waiting for '{program}': {e}"));
            }
        }
    };

    *current_pid.lock().unwrap_or_else(|e| e.into_inner()) = None;

    for t in [out_t, err_t].into_iter().flatten() {
        let _ = t.join();
    }

    if was_cancelled || cancelled.load(Ordering::Relaxed) {
        return Err("Cancelled.".to_string());
    }

    if timed_out {
        return Err(format!(
            "'{program} {}' timed out after {} minutes.",
            args.join(" "),
            timeout.as_secs() / 60
        ));
    }
    let status = status?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("Cancelled.".to_string());
    }
    Ok(status.code().unwrap_or(-1))
}

pub fn cancel(run_id: &str) -> Result<bool, String> {
    let pid = {
        let map = running().lock().unwrap_or_else(|e| e.into_inner());
        let Some(h) = map.get(run_id) else {
            return Ok(false);
        };
        h.cancelled.store(true, Ordering::Relaxed);
        let pid = *h.current_pid.lock().unwrap_or_else(|e| e.into_inner());
        pid
    };
    if let Some(p) = pid {
        let _ = clis::kill_tree(p);
    }
    Ok(true)
}

pub fn cancel_all() {
    let pids: Vec<u32> = {
        let map = running().lock().unwrap_or_else(|e| e.into_inner());
        map.values()
            .filter_map(|h| {
                h.cancelled.store(true, Ordering::Relaxed);
                *h.current_pid.lock().unwrap_or_else(|e| e.into_inner())
            })
            .collect()
    };
    for pid in pids {
        let _ = clis::kill_tree(pid);
    }
}

pub fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed).trim().to_string()
}

pub fn validate_version(v: &str) -> Result<(), String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?$").expect("valid semver regex")
    });
    if v.is_empty() {
        return Err("Version cannot be empty.".to_string());
    }
    if !re.is_match(v) {
        return Err(format!(
            "Invalid version '{v}'. Expected semver like 1.2.0 or 1.2.0-alpha.3."
        ));
    }
    Ok(())
}

pub fn suggest_next_version(current: Option<&str>) -> String {
    let Some(cur) = current.map(normalize_version).filter(|s| !s.is_empty()) else {
        return "0.1.0".to_string();
    };
    if let Some((base, pre)) = cur.split_once('-') {
        if let Some((prefix, tail)) = pre.rsplit_once('.') {
            if let Some(num) = tail.parse::<u64>().ok().and_then(|v| v.checked_add(1)) {
                return format!("{base}-{prefix}.{num}");
            }
        }
        return format!("{base}-{pre}.1");
    }
    let parts: Vec<&str> = cur.split('.').collect();
    if parts.len() == 3 {
        if let Some(patch) = parts[2].parse::<u64>().ok().and_then(|v| v.checked_add(1)) {
            return format!("{}.{}.{patch}", parts[0], parts[1]);
        }
    }
    "0.1.0".to_string()
}

pub fn numeric_version_prefix(v: &str) -> String {
    v.split('-').next().unwrap_or(v).to_string()
}

fn is_gloria_setup_repo(repo_root: &Path) -> bool {
    if !repo_root.join("crates/gloria-pack").is_dir() {
        return false;
    }
    let npm_pkg = repo_root.join("npm/package.json");
    if let Ok(raw) = read_utf8(&npm_pkg) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            return val.get("name").and_then(|v| v.as_str()) == Some("gloria-setup");
        }
    }
    false
}

fn parse_toml_header(trimmed: &str) -> Option<String> {
    if !trimmed.starts_with('[') {
        return None;
    }
    if trimmed.starts_with("[[") {
        // Array-of-tables headers (e.g. `[[bin]]`) end the active standard table section.
        return Some(String::new());
    }
    let end = trimmed.find(']')?;
    let after = trimmed[end + 1..].trim();
    if !after.is_empty() && !after.starts_with('#') {
        return None;
    }
    Some(trimmed[1..end].trim().to_string())
}

fn read_toml_section_version(raw: &str, sections: &[&str]) -> Option<String> {
    let mut current_section = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(sec) = parse_toml_header(trimmed) {
            current_section = sec;
            continue;
        }
        if sections.contains(&current_section.as_str()) {
            if let Some(rest) = trimmed.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    let val = rest.trim();
                    if let Some(inner) = val
                        .strip_prefix('"')
                        .and_then(|s| s.split('"').next())
                        .or_else(|| val.strip_prefix('\'').and_then(|s| s.split('\'').next()))
                    {
                        return Some(inner.to_string());
                    }
                }
            }
        }
    }
    None
}

fn replace_toml_section_version(raw: &str, sections: &[&str], new_version: &str) -> Option<String> {
    static DQ_RE: OnceLock<Regex> = OnceLock::new();
    static SQ_RE: OnceLock<Regex> = OnceLock::new();
    let dq_re = DQ_RE.get_or_init(|| {
        Regex::new(r#"^(\s*version\s*=\s*")([^"]+)(".*)$"#).expect("valid toml dq version regex")
    });
    let sq_re = SQ_RE.get_or_init(|| {
        Regex::new(r"^(\s*version\s*=\s*')([^']+)('.*)$").expect("valid toml sq version regex")
    });
    let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut current_section = String::new();
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();

    for line in raw.split('\n') {
        let line_clean = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line_clean.trim();
        if let Some(sec) = parse_toml_header(trimmed) {
            current_section = sec;
            out_lines.push(line_clean.to_string());
            continue;
        }
        if !changed && sections.contains(&current_section.as_str()) {
            if let Some(cap) = dq_re.captures(line_clean).or_else(|| sq_re.captures(line_clean)) {
                out_lines.push(format!("{}{new_version}{}", &cap[1], &cap[3]));
                changed = true;
                continue;
            }
        }
        out_lines.push(line_clean.to_string());
    }

    if changed {
        Some(out_lines.join(line_ending))
    } else {
        None
    }
}

fn read_json_version(raw: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(str::to_string))
}

/// Byte range of the top-level `"version"` string value in a JSON document.
fn top_level_json_version_span(raw: &str) -> Option<(usize, usize)> {
    let b = raw.as_bytes();
    // Index just past the closing quote of the JSON string opening at `j`.
    let skip_str = |mut j: usize| -> usize {
        j += 1;
        while j < b.len() {
            match b[j] {
                b'\\' => j += 2,
                b'"' => return j + 1,
                _ => j += 1,
            }
        }
        b.len()
    };
    let skip_ws = |mut k: usize| -> usize {
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        k
    };
    let mut depth = 0i32;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let end = skip_str(i);
                if depth == 1 && &raw[i..end] == "\"version\"" {
                    let k = skip_ws(end);
                    if k < b.len() && b[k] == b':' {
                        let v = skip_ws(k + 1);
                        if v < b.len() && b[v] == b'"' {
                            let vend = skip_str(v);
                            if vend > v + 1 && b.get(vend - 1) == Some(&b'"') {
                                return Some((v + 1, vend - 1));
                            }
                            return None;
                        }
                    }
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Replaces only the top-level `"version"` value, never one nested in dependencies or scripts.
fn replace_first_json_version(raw: &str, new_version: &str) -> Option<String> {
    let (start, end) = top_level_json_version_span(raw)?;
    Some(format!("{}{new_version}{}", &raw[..start], &raw[end..]))
}

fn readme_ref_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"projectGloria/GloriaSetup@v([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)")
            .expect("valid readme ref regex")
    })
}

fn gloria_toml_version_dq_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?m)^(version\s*=\s*")([^"]+)(")"#).expect("valid gloria dq regex"))
}

fn gloria_toml_version_sq_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^(version\s*=\s*')([^']+)(')").expect("valid gloria sq regex"))
}

fn gradle_version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?m)^(\s*versionName\s*=?\s*")([^"]+)(")"#).expect("valid gradle version regex")
    })
}

fn pubspec_version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^(version:\s*)([^\s#]+)").expect("valid pubspec version regex"))
}

fn detect_version_files(repo_root: &Path, is_gloria_setup: bool) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();

    if is_gloria_setup {
        if let Ok(raw) = read_utf8(&repo_root.join("Cargo.toml")) {
            if let Some(v) = read_toml_section_version(&raw, &["workspace.package"]) {
                found.push(("Cargo.toml".to_string(), v));
            }
        }
        if let Ok(raw) = read_utf8(&repo_root.join("npm/package.json")) {
            if let Some(v) = read_json_version(&raw) {
                found.push(("npm/package.json".to_string(), v));
            }
        }
        if let Ok(raw) = read_utf8(&repo_root.join("README.md")) {
            if let Some(cap) = readme_ref_re().captures(&raw) {
                found.push(("README.md".to_string(), cap[1].to_string()));
            }
        }
        return found;
    }

    // Priority order determines primary version: gloria.toml > package.json > tauri.conf > Cargo.toml > others
    let gloria_path = repo_root.join("gloria.toml");
    if gloria_path.is_file() {
        if let Ok(raw) = read_utf8(&gloria_path) {
            if let Some(cap) = gloria_toml_version_dq_re()
                .captures(&raw)
                .or_else(|| gloria_toml_version_sq_re().captures(&raw))
            {
                found.push(("gloria.toml".to_string(), cap[2].to_string()));
            }
        }
    }

    for rel in ["package.json", "package-lock.json", "src-tauri/tauri.conf.json", "tauri.conf.json"] {
        let p = repo_root.join(rel);
        if p.is_file() {
            if let Ok(raw) = read_utf8(&p) {
                if let Some(v) = read_json_version(&raw) {
                    found.push((rel.to_string(), v));
                }
            }
        }
    }

    for rel in ["src-tauri/Cargo.toml", "Cargo.toml"] {
        let p = repo_root.join(rel);
        if p.is_file() {
            if let Ok(raw) = read_utf8(&p) {
                if let Some(v) = read_toml_section_version(&raw, &["package", "workspace.package"]) {
                    found.push((rel.to_string(), v));
                }
            }
        }
    }

    let ext_manifest = repo_root.join("manifest.json");
    if ext_manifest.is_file() {
        if let Ok(raw) = read_utf8(&ext_manifest) {
            if raw.contains("manifest_version") {
                if let Some(v) = read_json_version(&raw) {
                    found.push(("manifest.json".to_string(), v));
                }
            }
        }
    }

    let gradle_re = gradle_version_re();
    for rel in [
        "android/app/build.gradle",
        "android/app/build.gradle.kts",
        "app/build.gradle.kts",
    ] {
        let p = repo_root.join(rel);
        if p.is_file() {
            if let Ok(raw) = read_utf8(&p) {
                if let Some(cap) = gradle_re.captures(&raw) {
                    found.push((rel.to_string(), cap[2].to_string()));
                }
            }
        }
    }

    let py_path = repo_root.join("pyproject.toml");
    if py_path.is_file() {
        if let Ok(raw) = read_utf8(&py_path) {
            if let Some(v) = read_toml_section_version(&raw, &["project"]) {
                found.push(("pyproject.toml".to_string(), v));
            }
        }
    }

    let pub_path = repo_root.join("pubspec.yaml");
    if pub_path.is_file() {
        if let Ok(raw) = read_utf8(&pub_path) {
            if let Some(cap) = pubspec_version_re().captures(&raw) {
                found.push(("pubspec.yaml".to_string(), cap[2].to_string()));
            }
        }
    }

    found
}

pub fn preflight(repo_path: &Path) -> Result<ReleasePreflight, String> {
    if !repo_path.is_dir() {
        return Err(format!("Repository '{}' does not exist.", repo_path.display()));
    }
    let repo_name = git_repo_name(repo_path);

    let is_gloria_setup = is_gloria_setup_repo(repo_path);
    let has_gloria_toml = repo_path.join("gloria.toml").is_file();
    let raw_files = detect_version_files(repo_path, is_gloria_setup);
    let current_version = raw_files.first().map(|(_, v)| v.clone());
    let primary_numeric = current_version.as_deref().map(numeric_version_prefix);

    let version_files = raw_files
        .into_iter()
        .map(|(path, version)| {
            let matches_primary = match (&current_version, &primary_numeric) {
                (Some(primary), Some(num)) => {
                    if path == "manifest.json" {
                        &version == num
                    } else {
                        &version == primary
                    }
                }
                _ => true,
            };
            ReleaseVersionFile {
                path,
                version,
                matches_primary,
            }
        })
        .collect();

    let suggested_version = suggest_next_version(current_version.as_deref());

    let mut blockers = Vec::new();

    let mut git_branch = None;
    let mut dirty_files = Vec::new();
    if !repo_path.join(".git").exists() {
        blockers.push("Not a git repository.".to_string());
    } else {
        match current_branch(repo_path) {
            Ok(branch) => {
                if branch != "main" {
                    blockers.push(format!("Current branch is '{branch}' (releases must run on 'main')."));
                }
                git_branch = Some(branch);
            }
            Err(err) => blockers.push(err),
        }
        match porcelain_paths_c(repo_path, None) {
            Ok(paths) => {
                if let Err(err) = protect_release_files(&paths, is_gloria_setup, false) {
                    blockers.push(err);
                }
                dirty_files = paths;
            }
            Err(err) => blockers.push(err),
        }
        if checked_output(repo_path, "git", &["remote", "get-url", "origin"], None).is_err() {
            blockers.push("Cannot determine the origin remote.".into());
        }
    }

    // Workflow status (missing/custom release.yml is auto-bootstrapped via GloriaSetup)
    let wf_path = repo_path.join(".github/workflows/release.yml");
    let workflow_status = if !wf_path.is_file() {
        "missing".to_string()
    } else if is_gloria_setup {
        "ready".to_string()
    } else if let Ok(raw) = read_utf8(&wf_path) {
        if uses_gloria_workflows(&raw) {
            "ready".to_string()
        } else {
            "custom".to_string()
        }
    } else {
        "custom".to_string()
    };

    // gh CLI + recent releases
    let gh_available = run_capture_in_dir(repo_path, "gh", &["--version"], SHORT_TIMEOUT)
        .map(|(c, _, _, t)| !t && c == Some(0))
        .unwrap_or(false);
    if !gh_available {
        blockers.push("GitHub CLI (gh) is not installed or not on PATH.".to_string());
    }

    let mut existing_tags = Vec::new();
    let mut last_release = None;
    if gh_available {
        match github_preflight(repo_path) {
            Ok(tags) => {
                last_release = tags.first().cloned();
                existing_tags = tags;
            }
            Err(err) => blockers.push(err),
        }
    }

    let dev_self_release = if cfg!(debug_assertions) {
        let target_dir = repo_path.join("src-tauri").join("target");
        let norm = |p: &Path| crate::brain_core::normalize_path(p).to_ascii_lowercase();
        let td = norm(&target_dir);
        let prefix = if td.ends_with('\\') { td.clone() } else { format!("{td}\\") };
        std::env::current_exe()
            .ok()
            .is_some_and(|exe| {
                let e = norm(&exe);
                e == td || e.starts_with(&prefix)
            })
    } else {
        false
    };

    let has_check_bat = repo_path.join("gloriaTools/check.bat").is_file();

    let mut bootstrap_plan = Vec::new();
    if !is_gloria_setup {
        let is_desktop = is_desktop_app(repo_path);
        if !has_gloria_toml && is_desktop {
            bootstrap_plan.push("Create gloria.toml from repo manifests".to_string());
        }
        if workflow_status == "missing" {
            bootstrap_plan.push("Create .github/workflows/release.yml (GloriaSetup template)".to_string());
        } else if workflow_status == "custom" {
            bootstrap_plan.push("Migrate .github/workflows/release.yml to GloriaSetup template".to_string());
        }
    }
    let needs_bootstrap = !bootstrap_plan.is_empty();

    Ok(ReleasePreflight {
        repo_name,
        repo_path: repo_path.to_string_lossy().to_string(),
        current_version,
        suggested_version,
        version_files,
        git_branch,
        dirty_files,
        last_release,
        existing_tags,
        workflow_status,
        has_gloria_toml,
        is_gloria_setup,
        gh_available,
        dev_self_release,
        has_check_bat,
        needs_bootstrap,
        bootstrap_plan,
        blockers,
    })
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppStack {
    Tauri,
    Electron,
    Rust,
    Extension,
    Android,
    Python,
    Unknown,
}

fn detect_app_stack(repo_root: &Path) -> AppStack {
    if repo_root.join("src-tauri/tauri.conf.json").is_file()
        || repo_root.join("tauri.conf.json").is_file()
    {
        return AppStack::Tauri;
    }
    let ext_manifest = repo_root.join("manifest.json");
    if ext_manifest.is_file()
        && read_utf8(&ext_manifest)
            .map(|r| r.contains("manifest_version"))
            .unwrap_or(false)
    {
        return AppStack::Extension;
    }
    if repo_root.join("android/app/build.gradle").is_file()
        || repo_root.join("android/app/build.gradle.kts").is_file()
        || repo_root.join("app/build.gradle.kts").is_file()
    {
        return AppStack::Android;
    }
    let pkg_path = repo_root.join("package.json");
    if pkg_path.is_file() {
        if let Ok(raw) = read_utf8(&pkg_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                let has_electron = ["dependencies", "devDependencies"].iter().any(|k| {
                    val.get(k)
                        .and_then(|d| d.as_object())
                        .is_some_and(|o| o.contains_key("electron") || o.contains_key("electron-builder"))
                });
                if has_electron {
                    return AppStack::Electron;
                }
            }
        }
    }
    if repo_root.join("Cargo.toml").is_file() || repo_root.join("src-tauri/Cargo.toml").is_file() {
        return AppStack::Rust;
    }
    if repo_root.join("pyproject.toml").is_file() || repo_root.join("requirements.txt").is_file() {
        return AppStack::Python;
    }
    AppStack::Unknown
}

fn is_desktop_app(repo_root: &Path) -> bool {
    matches!(
        detect_app_stack(repo_root),
        AppStack::Tauri | AppStack::Electron | AppStack::Rust | AppStack::Python
    )
}

fn find_ico_recursive(dir: &Path, root: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if matches!(
                name.as_str(),
                "node_modules" | "target" | ".git" | "dist" | "stage" | ".venv"
            ) {
                continue;
            }
            find_ico_recursive(&path, root, depth + 1, out);
        } else if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
        {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

fn find_best_ico(repo_root: &Path) -> Option<String> {
    let mut found = Vec::new();
    find_ico_recursive(repo_root, repo_root, 0, &mut found);
    if found.is_empty() {
        return None;
    }
    for preferred in ["Gloria.ico", "src-tauri/icons/icon.ico", "icons/icon.ico"] {
        if let Some(hit) = found.iter().find(|p| p.eq_ignore_ascii_case(preferred)) {
            return Some(hit.clone());
        }
    }
    found.sort();
    found.into_iter().next()
}

fn detect_main_exe(repo_root: &Path, repo_name: &str, stack: AppStack) -> String {
    if let Ok(raw) = read_utf8(&repo_root.join("gloria.toml")) {
        if let Ok(val) = raw.parse::<toml::Value>() {
            if let Some(exe) = val.get("main_exe").and_then(|v| v.as_str()) {
                if !exe.trim().is_empty() {
                    return exe.trim().to_string();
                }
            }
        }
    }
    for rel in ["src-tauri/Cargo.toml", "Cargo.toml"] {
        let p = repo_root.join(rel);
        if p.is_file() {
            if let Ok(raw) = read_utf8(&p) {
                if let Ok(val) = raw.parse::<toml::Value>() {
                    if let Some(bins) = val.get("bin").and_then(|b| b.as_array()) {
                        if let Some(name) = bins.first().and_then(|b| b.get("name")).and_then(|v| v.as_str()) {
                            return format!("{name}.exe");
                        }
                    }
                    if let Some(name) = val
                        .get("package")
                        .and_then(|pkg| pkg.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        return format!("{name}.exe");
                    }
                }
            }
        }
    }
    if stack == AppStack::Electron {
        if let Ok(raw) = read_utf8(&repo_root.join("package.json")) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(prod) = val
                    .get("build")
                    .and_then(|b| b.get("productName"))
                    .and_then(|v| v.as_str())
                    .or_else(|| val.get("name").and_then(|v| v.as_str()))
                {
                    if !prod.trim().is_empty() {
                        return format!("{}.exe", prod.trim());
                    }
                }
            }
        }
    }
    format!("{repo_name}.exe")
}

fn detect_description(repo_root: &Path, repo_name: &str) -> String {
    if let Ok(raw) = read_utf8(&repo_root.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(desc) = val.get("description").and_then(|v| v.as_str()) {
                if !desc.trim().is_empty() {
                    return desc.trim().to_string();
                }
            }
        }
    }
    for rel in ["src-tauri/Cargo.toml", "Cargo.toml"] {
        if let Ok(raw) = read_utf8(&repo_root.join(rel)) {
            if let Ok(val) = raw.parse::<toml::Value>() {
                if let Some(desc) = val
                    .get("package")
                    .and_then(|p| p.get("description"))
                    .and_then(|v| v.as_str())
                {
                    if !desc.trim().is_empty() {
                        return desc.trim().to_string();
                    }
                }
            }
        }
    }
    format!("{repo_name} desktop application")
}

fn detect_tauri_identifier(repo_root: &Path) -> Option<String> {
    for rel in ["src-tauri/tauri.conf.json", "tauri.conf.json"] {
        let p = repo_root.join(rel);
        if p.is_file() {
            if let Ok(raw) = read_utf8(&p) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(id) = val.get("identifier").and_then(|v| v.as_str()) {
                        if !id.trim().is_empty() {
                            return Some(id.trim().to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn validate_safe_artifact_name(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value != value.trim() {
        return Err(format!("Invalid {label} '{value}': must be non-empty without leading/trailing whitespace."));
    }
    if value.starts_with('.') || value.contains("..") {
        return Err(format!("Invalid {label} '{value}': cannot start with '.' or contain '..'."));
    }
    let ok = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '));
    if !ok {
        return Err(format!(
            "Invalid {label} '{value}': contains characters unsafe for YAML/PowerShell."
        ));
    }
    Ok(())
}

fn build_steps_for_stack(repo_root: &Path, repo_name: &str, main_exe: &str, stack: AppStack) -> Result<String, String> {
    validate_safe_artifact_name("repo_name", repo_name)?;
    if matches!(stack, AppStack::Tauri | AppStack::Rust) {
        validate_safe_artifact_name("main_exe", main_exe)?;
    }
    let has_pkg_lock = repo_root.join("package-lock.json").is_file();
    let has_cargo_lock = repo_root.join("src-tauri/Cargo.lock").is_file() || repo_root.join("Cargo.lock").is_file();
    let has_tsconfig = repo_root.join("tsconfig.json").is_file();
    let npm_cache_line = if has_pkg_lock {
        "\n          cache: \"npm\""
    } else {
        ""
    };

    match stack {
        AppStack::Tauri => {
            let install_cmd = if has_pkg_lock { "npm ci" } else { "npm install" };
            let test_cmd = if has_cargo_lock {
                "cargo test --manifest-path src-tauri/Cargo.toml --locked"
            } else {
                "cargo test --manifest-path src-tauri/Cargo.toml"
            };
            let ts_line = if has_tsconfig { "          npx tsc --noEmit\n" } else { "" };
            Ok(format!(
                r#"      - name: Setup Node.js
        uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7
        with:
          node-version: "22"{npm_cache_line}

      - name: Setup Rust
        uses: dtolnay/rust-toolchain@39008827e6b4319a349e9a42dfc90579dd25f1ca # stable

      - name: Cache Rust build
        uses: swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2
        with:
          workspaces: "src-tauri -> target"
          cache-on-failure: true

      - name: Install dependencies
        shell: pwsh
        run: {install_cmd}

      - name: Run frontend and Rust checks
        shell: pwsh
        run: |
{ts_line}          {test_cmd}

      - name: Build Tauri release binary
        shell: pwsh
        run: npx tauri build --no-bundle

      - name: Stage application payload
        shell: pwsh
        run: |
          $ErrorActionPreference = "Stop"
          if (Test-Path stage) {{ Remove-Item -Recurse -Force stage }}
          New-Item -ItemType Directory -Path stage | Out-Null
          $bin = 'src-tauri\target\release\{main_exe}'
          if (-not (Test-Path $bin)) {{ throw "Built binary not found: $bin" }}
          Copy-Item $bin 'stage\{main_exe}'"#
            ))
        }
        AppStack::Electron => {
            let install_cmd = if has_pkg_lock { "npm ci" } else { "npm install" };
            Ok(format!(
                r#"      - name: Setup Node.js
        uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7
        with:
          node-version: "22"{npm_cache_line}

      - name: Install dependencies
        shell: pwsh
        run: {install_cmd}

      - name: Build Electron app
        shell: pwsh
        run: npx electron-builder --win --x64 --dir --publish never

      - name: Stage application payload
        shell: pwsh
        run: |
          $ErrorActionPreference = "Stop"
          if (Test-Path stage) {{ Remove-Item -Recurse -Force stage }}
          New-Item -ItemType Directory -Path stage | Out-Null
          Copy-Item 'dist\win-unpacked\*' 'stage\' -Recurse -Force"#
            ))
        }
        AppStack::Rust => {
            let locked = if has_cargo_lock { " --locked" } else { "" };
            Ok(format!(
                r#"      - name: Setup Rust
        uses: dtolnay/rust-toolchain@39008827e6b4319a349e9a42dfc90579dd25f1ca # stable

      - name: Cache Rust build
        uses: swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2
        with:
          cache-on-failure: true

      - name: Run Rust tests
        shell: pwsh
        run: cargo test{locked}

      - name: Build release binary
        shell: pwsh
        run: cargo build --release{locked}

      - name: Stage application payload
        shell: pwsh
        run: |
          $ErrorActionPreference = "Stop"
          if (Test-Path stage) {{ Remove-Item -Recurse -Force stage }}
          New-Item -ItemType Directory -Path stage | Out-Null
          $bin = 'target\release\{main_exe}'
          if (-not (Test-Path $bin)) {{ throw "Built binary not found: $bin" }}
          Copy-Item $bin 'stage\{main_exe}'"#
            ))
        }
        AppStack::Extension => {
            let has_pkg = repo_root.join("package.json").is_file();
            let build_step = if has_pkg {
                let install_cmd = if has_pkg_lock { "npm ci" } else { "npm install" };
                format!(
                    r#"      - name: Setup Node.js
        uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7
        with:
          node-version: "22"{npm_cache_line}

      - name: Build extension
        shell: pwsh
        run: |
          {install_cmd}
          npm run build
"#
                )
            } else {
                String::new()
            };
            let archive_cmd = if repo_root.join("dist").is_dir() || has_pkg {
                "Compress-Archive -Path 'dist\\*' -DestinationPath $dest -Force"
            } else {
                "Get-ChildItem -Force | Where-Object { $_.Name -notin @('.git', 'stage') } | Compress-Archive -DestinationPath $dest -Force"
            };
            Ok(format!(
                r#"{build_step}      - name: Package extension
        shell: pwsh
        run: |
          $ErrorActionPreference = "Stop"
          if (Test-Path stage) {{ Remove-Item -Recurse -Force stage }}
          New-Item -ItemType Directory -Path stage | Out-Null
          $dest = Join-Path 'stage' ('{repo_name}-' + $env:VERSION + '.zip')
          {archive_cmd}"#
            ))
        }
        other => Err(format!(
            "Cannot auto-generate .github/workflows/release.yml for stack '{other:?}' yet. Add .github/workflows/release.yml manually."
        )),
    }
}

/// Parses raw NUL-separated output of `git status --porcelain=v1 -z -uall`.
fn parse_porcelain_z(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut parts = bytes.split(|&b| b == 0);
    while let Some(entry) = parts.next() {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let x = entry[0];
        let y = entry[1];
        let path = String::from_utf8_lossy(&entry[3..]).replace('\\', "/");
        if !path.is_empty() {
            out.push(path);
        }
        // Renames/copies emit `XY new_path\0old_path\0`; skip the trailing old_path token.
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            let _ = parts.next();
        }
    }
    out
}

fn checked_output(
    repo: &Path, program: &str, args: &[&str], cancel: Option<&CancelState<'_>>,
) -> Result<String, String> {
    let (status, out, err, timed_out) = run_capture_in_dir_c(repo, program, args, SHORT_TIMEOUT, cancel)?;
    if timed_out || status != Some(0) || out.trim().is_empty() {
        return Err(format!("{program} {} failed: {}", args.join(" "),
            if timed_out { "timed out" } else if err.is_empty() { "no valid response" } else { &err }));
    }
    Ok(out.trim().to_string())
}

fn ensure_unpublished(tag: &str, code: Option<i32>, err: &str, timeout: bool) -> Result<(), String> {
    if !timeout && code == Some(0) {
        return Err(format!("Release {tag} already exists on GitHub."));
    }
    // gh release view reports missing tags separately from transport/auth failures.
    if !timeout && code == Some(1) && err.trim().eq_ignore_ascii_case("release not found") {
        return Ok(());
    }
    Err(format!("Unable to verify release {tag} on GitHub: {}", if timeout { "timed out" } else { err }))
}

fn current_branch(repo: &Path) -> Result<String, String> {
    checked_output(repo, "git", &["branch", "--show-current"], None)
        .map_err(|e| format!("Cannot confirm Git branch. Check for a detached HEAD. {e}"))
}

fn github_preflight(repo: &Path) -> Result<Vec<String>, String> {
    let permission = checked_output(repo, "gh", &["repo", "view", "--json", "viewerPermission", "--jq", ".viewerPermission"], None)?;
    if !matches!(permission.as_str(), "ADMIN" | "MAINTAIN" | "WRITE") {
        return Err("GitHub write access is required to release. Check gh authentication.".into());
    }
    let out = checked_output(repo, "gh", &["release", "list", "--limit", "15", "--json", "tagName"], None)?;
    #[derive(Deserialize)]
    struct Tag { #[serde(rename = "tagName")] name: String }
    serde_json::from_str::<Vec<Tag>>(&out)
        .map(|items| items.into_iter().map(|item| item.name).collect())
        .map_err(|e| format!("Cannot read GitHub release list: {e}"))
}

fn porcelain_paths_c(repo: &Path, cancel: Option<&CancelState<'_>>) -> Result<Vec<String>, String> {
    let (code, out, err, timeout) = run_capture_raw_in_dir(
        repo, "git", &["status", "--porcelain=v1", "-z", "-uall"], SHORT_TIMEOUT, cancel,
    )?;
    if timeout || code != Some(0) || out.len() >= MAX_CAPTURE_BYTES || (!out.is_empty() && !out.ends_with(&[0])) {
        return Err(format!("Cannot reliably determine Git changes: {}", clis::clean_output(&err)));
    }
    Ok(parse_porcelain_z(&out))
}

fn protect_release_files(dirty: &[String], setup: bool, formatting: bool) -> Result<(), String> {
    let paths = [
        "gloria.toml", "package.json", "package-lock.json", "src-tauri/tauri.conf.json",
        "tauri.conf.json", "Cargo.toml", "Cargo.lock", "src-tauri/Cargo.toml",
        "src-tauri/Cargo.lock", "manifest.json", "android/app/build.gradle",
        "android/app/build.gradle.kts", "app/build.gradle.kts", "pyproject.toml",
        "pubspec.yaml", ".github/workflows/release.yml",
    ];
    let conflicts = dirty.iter().filter(|p| {
        let path = p.to_ascii_lowercase();
        paths.iter().any(|name| name.eq_ignore_ascii_case(&path)) || (setup && matches!(path.as_str(), "npm/package.json" | "readme.md"))
            || (formatting && path.ends_with(".rs"))
    }).cloned().collect::<Vec<_>>();
    if !conflicts.is_empty() {
        return Err(format!("Commit or stash changes to release files first: {}", conflicts.join(", ")));
    }
    Ok(())
}

/// The GitHub repo name from `origin` (so gloria.toml id/name match it), else the folder name.
pub fn git_repo_name(repo: &Path) -> String {
    if let Ok((Some(0), out, _, false)) =
        run_capture_in_dir(repo, "git", &["remote", "get-url", "origin"], SHORT_TIMEOUT)
    {
        let url = out.trim().trim_end_matches('/');
        let url = url.strip_suffix(".git").unwrap_or(url);
        if let Some(name) = url.rsplit(['/', ':']).next().filter(|n| !n.is_empty()) {
            return name.to_string();
        }
    }
    repo.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("App")
        .to_string()
}

/// True when release.yml uses the shared GloriaSetup jobs (any ref: @v0, @main, ...).
fn uses_gloria_workflows(raw: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"GloriaSetup/\.github/workflows/app-check\.yml@").expect("valid regex"))
        .is_match(raw)
}

/// The shared release.yml template, read from GloriaSetup: the sibling checkout
/// `..\GloriaSetup\templates\release.yml` first, then GitHub through `gh api`.
pub fn load_release_template(repo_root: &Path) -> Result<String, String> {
    if let Some(local) = repo_root
        .parent()
        .map(|p| p.join("GloriaSetup").join("templates").join("release.yml"))
        .filter(|p| p.is_file())
    {
        return read_utf8(&local);
    }
    static REMOTE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    {
        let guard = REMOTE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, cached)) = guard.as_ref() {
            if at.elapsed() < TEMPLATE_CACHE_TTL {
                return Ok(cached.clone());
            }
        }
    }
    let fetched = match run_capture_in_dir(
        repo_root,
        "gh",
        &[
            "api",
            "-H",
            "Accept: application/vnd.github.raw",
            "repos/projectGloria/GloriaSetup/contents/templates/release.yml",
        ],
        SHORT_TIMEOUT,
    ) {
        Ok((Some(0), out, _, false)) if out.contains("jobs:") => Ok(out),
        Ok((_, _, err, _)) => Err(format!(
            "Could not read the GloriaSetup release template (no ..\\GloriaSetup checkout; gh api failed: {}).",
            err.trim()
        )),
        Err(e) => Err(format!("Could not read the GloriaSetup release template: {e}")),
    }?;
    *REMOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), fetched.clone()));
    Ok(fetched)
}

/// Steps of a custom workflow that build the app (checkout, artifact, release and
/// GloriaSetup steps are dropped), re-indented for the template's `build` job.
fn extract_custom_build_steps(raw: &str) -> Option<String> {
    let text = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let mut steps: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() != "steps:" {
            i += 1;
            continue;
        }
        i += 1;
        let mut base: Option<usize> = None;
        let mut items: Vec<Vec<&str>> = Vec::new();
        while i < lines.len() {
            let line = lines[i];
            let indent = line.len() - line.trim_start().len();
            if !line.trim().is_empty() {
                let is_item = line.trim_start().starts_with("- ");
                match base {
                    None if !is_item => break,
                    None => base = Some(indent),
                    Some(b) if indent < b => break,
                    _ => {}
                }
                if Some(indent) == base && is_item {
                    items.push(Vec::new());
                }
            }
            if let Some(cur) = items.last_mut() {
                cur.push(line);
            }
            i += 1;
        }
        let b = base.unwrap_or(0);
        for item in items {
            let text = item
                .iter()
                .map(|ln| {
                    if ln.trim().is_empty() {
                        String::new()
                    } else {
                        let cut = b.min(ln.len() - ln.trim_start().len());
                        format!("      {}", &ln[cut..])
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            steps.push(text.trim_end().to_string());
        }
    }
    const SKIP: &[&str] = &[
        "actions/checkout",
        "upload-artifact",
        "download-artifact",
        "action-gh-release",
        "gh release",
        "GloriaSetup",
        "gloria-setup",
    ];
    let kept: Vec<String> = steps
        .into_iter()
        .filter(|st| !SKIP.iter().any(|k| st.contains(k)))
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(format!(
            "      # Migrated from release.yml.pre-gloria: these steps must copy the app into stage/.\n{}",
            kept.join("\n")
        ))
    }
}

pub fn bootstrap_gloria_setup(
    repo_root: &Path,
    version_override: Option<&str>,
) -> Result<Vec<String>, String> {
    if current_branch(repo_root)? != "main" {
        return Err("Set up releases on main.".into());
    }
    protect_release_files(&porcelain_paths_c(repo_root, None)?, is_gloria_setup_repo(repo_root), false)?;
    bootstrap_gloria_setup_with(repo_root, version_override, None)
}

/// Escapes a string for a TOML double-quoted basic string, including ASCII control chars.
pub fn toml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) <= 0x1F || c == '\u{007F}' => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Formats a `data_folders` TOML string: single-quoted literal string (`'%APPDATA%\...'`)
/// when free of `'` and control chars, otherwise a double-quoted `toml_escape` basic string.
fn toml_data_folder(path: &str) -> String {
    let can_literal = !path.contains('\'')
        && !path
            .chars()
            .any(|c| (c as u32) <= 0x1F || c == '\u{007F}');
    if can_literal {
        format!("'{path}'")
    } else {
        format!("\"{}\"", toml_escape(path))
    }
}

fn placeholder_build_step_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?ms)^      - name: Build\r?\n        shell: pwsh\r?\n        run: \|\r?\n          throw 'Replace this step with the app build, then copy the result into stage/'",
        )
        .expect("valid placeholder build step regex")
    })
}

fn bootstrap_gloria_setup_with(
    repo_root: &Path,
    version_override: Option<&str>,
    template_override: Option<&str>,
) -> Result<Vec<String>, String> {
    if !repo_root.is_dir() {
        return Err(format!("Repository '{}' does not exist.", repo_root.display()));
    }
    if is_gloria_setup_repo(repo_root) {
        return Ok(Vec::new());
    }

    let repo_name = git_repo_name(repo_root);
    let stack = detect_app_stack(repo_root);
    let main_exe = detect_main_exe(repo_root, &repo_name, stack);
    let mut created = Vec::new();

    // 1. gloria.toml (desktop apps only)
    let gloria_path = repo_root.join("gloria.toml");
    if !gloria_path.is_file() && is_desktop_app(repo_root) {
        let version = version_override
            .map(normalize_version)
            .filter(|v| !v.is_empty())
            .or_else(|| detect_version_files(repo_root, false).into_iter().next().map(|(_, v)| v))
            .unwrap_or_else(|| "0.1.0".to_string());
        let desc = toml_escape(&detect_description(repo_root, &repo_name));
        let ico = find_best_ico(repo_root).ok_or_else(|| {
            "No .ico icon found in repository. Add an .ico file (e.g. Gloria.ico or src-tauri/icons/icon.ico) so GloriaSetup can pack the installer.".to_string()
        })?;
        let mut lines = vec![
            format!("id = \"{}\"", toml_escape(&repo_name)),
            format!("name = \"{}\"", toml_escape(&repo_name)),
            format!("version = \"{}\"", toml_escape(&version)),
            format!("main_exe = \"{}\"", toml_escape(&main_exe)),
            format!("icon = \"{}\"", toml_escape(&ico)),
        ];
        lines.push("accent = \"#FF6B00\"".to_string());
        lines.push(format!("description = \"{desc}\""));
        if stack == AppStack::Tauri {
            lines.push("needs_webview2 = true".to_string());
        }
        let mut data_folders = vec![toml_data_folder(&format!("%APPDATA%\\{repo_name}"))];
        if let Some(ident) = detect_tauri_identifier(repo_root) {
            data_folders.push(toml_data_folder(&format!("%LOCALAPPDATA%\\{ident}")));
        }
        lines.push(format!("data_folders = [{}]", data_folders.join(", ")));
        let content = format!("{}\n", lines.join("\n"));
        write_utf8_no_bom(&gloria_path, &content)?;
        created.push("gloria.toml".to_string());
    }

    // 2. .github/workflows/release.yml
    let wf_path = repo_root.join(".github/workflows/release.yml");
    let existing = if wf_path.is_file() { Some(read_utf8(&wf_path)?) } else { None };
    let needs_wf = existing.as_deref().map(|r| !uses_gloria_workflows(r)).unwrap_or(true);
    if needs_wf {
        let template = match template_override {
            Some(t) => t.to_string(),
            None => load_release_template(repo_root)?,
        };

        // A custom workflow is backed up; its build steps are kept when Brain has no
        // generic build for this stack.
        let build_steps = match (build_steps_for_stack(repo_root, &repo_name, &main_exe, stack), &existing) {
            (Ok(steps), _) => steps,
            (Err(e), Some(old)) => extract_custom_build_steps(old).ok_or(e)?,
            (Err(e), None) => return Err(e),
        };
        if let Some(old) = &existing {
            let backup = wf_path.with_file_name("release.yml.pre-gloria");
            if !backup.exists() {
                write_utf8_no_bom(&backup, old)?;
                // The migration backup stays local and is never staged.
            }
        }
        let placeholder_re = placeholder_build_step_re();
        if !placeholder_re.is_match(&template) {
            return Err("Could not locate placeholder Build step in GloriaSetup template.".to_string());
        }
        let rendered = placeholder_re
            .replace(&template, regex::NoExpand(build_steps.as_str()))
            .into_owned();
        if let Some(parent) = wf_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating .github/workflows/: {e}"))?;
        }
        write_utf8_no_bom(&wf_path, &rendered)?;
        created.push(".github/workflows/release.yml".to_string());
    }

    Ok(created)
}

#[cfg(test)]
pub fn bump_version_files(
    repo_root: &Path,
    new_version: &str,
    run_lockfile_cmds: bool,
) -> Result<Vec<String>, String> {
    bump_version_files_c(repo_root, new_version, run_lockfile_cmds, None, &mut Vec::new())
}

fn snapshot_for_rollback(backups: &mut Vec<(PathBuf, Vec<u8>)>, p: &Path) -> Result<(), String> {
    if p.is_file() && !backups.iter().any(|(existing, _)| existing == p) {
        let bytes = std::fs::read(p)
            .map_err(|e| format!("Failed reading '{}' for rollback snapshot: {e}", p.display()))?;
        backups.push((p.to_path_buf(), bytes));
    }
    Ok(())
}

fn bump_version_files_c(
    repo_root: &Path,
    new_version: &str,
    run_lockfile_cmds: bool,
    cancel: Option<&CancelState<'_>>,
    backups: &mut Vec<(PathBuf, Vec<u8>)>,
) -> Result<Vec<String>, String> {

    let res: Result<Vec<String>, String> = (|| {
        let is_gloria_setup = is_gloria_setup_repo(repo_root);
        let mut updated = Vec::new();

        if is_gloria_setup {
            let cargo_path = repo_root.join("Cargo.toml");
            if cargo_path.is_file() {
                let raw = read_utf8(&cargo_path)?;
                if let Some(next) = replace_toml_section_version(&raw, &["workspace.package"], new_version) {
                    snapshot_for_rollback(backups, &cargo_path)?;
                    write_utf8_no_bom(&cargo_path, &next)?;
                    updated.push("Cargo.toml".to_string());
                }
            }
            let npm_pkg = repo_root.join("npm/package.json");
            if npm_pkg.is_file() {
                let raw = read_utf8(&npm_pkg)?;
                if let Some(next) = replace_first_json_version(&raw, new_version) {
                    snapshot_for_rollback(backups, &npm_pkg)?;
                    write_utf8_no_bom(&npm_pkg, &next)?;
                    updated.push("npm/package.json".to_string());
                }
            }
            let readme = repo_root.join("README.md");
            if readme.is_file() {
                let raw = read_utf8(&readme)?;
                let re = readme_ref_re();
                if re.is_match(&raw) {
                    let replacement = format!("projectGloria/GloriaSetup@v{new_version}");
                    let next = re
                        .replace_all(&raw, regex::NoExpand(replacement.as_str()))
                        .into_owned();
                    snapshot_for_rollback(backups, &readme)?;
                    write_utf8_no_bom(&readme, &next)?;
                    updated.push("README.md".to_string());
                }
            }
            if run_lockfile_cmds && repo_root.join("Cargo.lock").is_file() {
                snapshot_for_rollback(backups, &repo_root.join("Cargo.lock"))?;
                let (code, _, err, timed_out) = run_capture_in_dir_c(
                    repo_root,
                    "cargo",
                    &["update", "--workspace", "--offline"],
                    LOCKFILE_TIMEOUT,
                    cancel,
                )?;
                if timed_out || code != Some(0) {
                    return Err(format!("cargo update --workspace --offline failed: {err}"));
                }
                updated.push("Cargo.lock".to_string());
            }
            return Ok(updated);
        }

        // gloria.toml
        let gloria_path = repo_root.join("gloria.toml");
        if gloria_path.is_file() {
            let raw = read_utf8(&gloria_path)?;
            let next = if gloria_toml_version_dq_re().is_match(&raw) {
                Some(
                    gloria_toml_version_dq_re()
                        .replace(&raw, |c: &regex::Captures| format!("{}{new_version}{}", &c[1], &c[3]))
                        .into_owned(),
                )
            } else if gloria_toml_version_sq_re().is_match(&raw) {
                Some(
                    gloria_toml_version_sq_re()
                        .replace(&raw, |c: &regex::Captures| format!("{}{new_version}{}", &c[1], &c[3]))
                        .into_owned(),
                )
            } else {
                None
            };
            if let Some(next) = next {
                snapshot_for_rollback(backups, &gloria_path)?;
                write_utf8_no_bom(&gloria_path, &next)?;
                updated.push("gloria.toml".to_string());
            }
        }

        // package.json + package-lock.json
        let pkg_path = repo_root.join("package.json");
        if pkg_path.is_file() {
            let raw = read_utf8(&pkg_path)?;
            if let Some(next) = replace_first_json_version(&raw, new_version) {
                snapshot_for_rollback(backups, &pkg_path)?;
                write_utf8_no_bom(&pkg_path, &next)?;
                updated.push("package.json".to_string());
            }
            let lock_path = repo_root.join("package-lock.json");
            if run_lockfile_cmds && lock_path.is_file() {
                snapshot_for_rollback(backups, &lock_path)?;
                let (code, _, err, timed_out) = run_capture_in_dir_c(
                    repo_root,
                    "npm",
                    &[
                        "version",
                        new_version,
                        "--no-git-tag-version",
                        "--allow-same-version",
                        "--ignore-scripts",
                    ],
                    LOCKFILE_TIMEOUT,
                    cancel,
                )?;
                if timed_out || code != Some(0) {
                    let (c2, _, err2, t2) = run_capture_in_dir_c(
                        repo_root,
                        "npm",
                        &["install", "--package-lock-only", "--ignore-scripts"],
                        LOCKFILE_TIMEOUT,
                        cancel,
                    )?;
                    if t2 || c2 != Some(0) {
                        return Err(format!(
                            "Failed updating package-lock.json: {err} / {err2}"
                        ));
                    }
                }
                updated.push("package-lock.json".to_string());
            }
        }

        // tauri.conf.json
        for rel in ["src-tauri/tauri.conf.json", "tauri.conf.json"] {
            let p = repo_root.join(rel);
            if p.is_file() {
                let raw = read_utf8(&p)?;
                if let Some(next) = replace_first_json_version(&raw, new_version) {
                    snapshot_for_rollback(backups, &p)?;
                    write_utf8_no_bom(&p, &next)?;
                    updated.push(rel.to_string());
                }
            }
        }

        // Cargo.toml + Cargo.lock
        for rel in ["src-tauri/Cargo.toml", "Cargo.toml"] {
            let p = repo_root.join(rel);
            if p.is_file() {
                let raw = read_utf8(&p)?;
                if let Some(next) =
                    replace_toml_section_version(&raw, &["package", "workspace.package"], new_version)
                {
                    snapshot_for_rollback(backups, &p)?;
                    write_utf8_no_bom(&p, &next)?;
                    updated.push(rel.to_string());
                }
                if run_lockfile_cmds {
                    if let Some(cargo_dir) = p.parent() {
                        let cargo_lock = cargo_dir.join("Cargo.lock");
                        if cargo_lock.is_file() {
                            snapshot_for_rollback(backups, &cargo_lock)?;
                            let (code, _, err, timed_out) = run_capture_in_dir_c(
                                cargo_dir,
                                "cargo",
                                &["update", "--workspace", "--offline"],
                                LOCKFILE_TIMEOUT,
                                cancel,
                            )?;
                            if timed_out || code != Some(0) {
                                return Err(format!(
                                    "cargo update --workspace --offline failed in {}: {err}",
                                    cargo_dir.display()
                                ));
                            }
                            let lock_rel = if rel.starts_with("src-tauri/") {
                                "src-tauri/Cargo.lock"
                            } else {
                                "Cargo.lock"
                            };
                            updated.push(lock_rel.to_string());
                        }
                    }
                }
            }
        }

        // Chrome extension manifest.json (numbers only)
        let ext_manifest = repo_root.join("manifest.json");
        if ext_manifest.is_file() {
            let raw = read_utf8(&ext_manifest)?;
            if raw.contains("manifest_version") {
                let numeric = numeric_version_prefix(new_version);
                if let Some(next) = replace_first_json_version(&raw, &numeric) {
                    snapshot_for_rollback(backups, &ext_manifest)?;
                    write_utf8_no_bom(&ext_manifest, &next)?;
                    updated.push("manifest.json".to_string());
                }
            }
        }

        // Android build.gradle / build.gradle.kts
        let gradle_re = gradle_version_re();
        for rel in [
            "android/app/build.gradle",
            "android/app/build.gradle.kts",
            "app/build.gradle.kts",
        ] {
            let p = repo_root.join(rel);
            if p.is_file() {
                let raw = read_utf8(&p)?;
                if gradle_re.is_match(&raw) {
                    let next = gradle_re
                        .replace(&raw, |c: &regex::Captures| format!("{}{new_version}{}", &c[1], &c[3]))
                        .into_owned();
                    snapshot_for_rollback(backups, &p)?;
                    write_utf8_no_bom(&p, &next)?;
                    updated.push(rel.to_string());
                }
            }
        }

        // pyproject.toml
        let py_path = repo_root.join("pyproject.toml");
        if py_path.is_file() {
            let raw = read_utf8(&py_path)?;
            if let Some(next) = replace_toml_section_version(&raw, &["project"], new_version) {
                snapshot_for_rollback(backups, &py_path)?;
                write_utf8_no_bom(&py_path, &next)?;
                updated.push("pyproject.toml".to_string());
            }
        }

        // pubspec.yaml
        let pub_path = repo_root.join("pubspec.yaml");
        if pub_path.is_file() {
            let raw = read_utf8(&pub_path)?;
            let re = pubspec_version_re();
            if re.is_match(&raw) {
                let next = re
                    .replace(&raw, |c: &regex::Captures| format!("{}{new_version}", &c[1]))
                    .into_owned();
                snapshot_for_rollback(backups, &pub_path)?;
                write_utf8_no_bom(&pub_path, &next)?;
                updated.push("pubspec.yaml".to_string());
            }
        }

        Ok(updated)
    })();

    if res.is_err() {
        for (path, original) in backups.drain(..) {
            let _ = std::fs::write(path, original);
        }
    }
    res
}

fn existing_workflow_run_ids(
    repo: &Path,
    head_sha: &str,
    cancel: Option<&CancelState<'_>>,
) -> Result<Vec<u64>, String> {
    let (code, out, _, timed_out) = run_capture_in_dir_c(
        repo,
        "gh",
        &[
            "run",
            "list",
            "--workflow",
            "release.yml",
            "--limit",
            "5",
            "--json",
            "databaseId,headSha",
        ],
        SHORT_TIMEOUT,
        cancel,
    )?;
    if timed_out || code != Some(0) {
        return Err("Could not establish the previous GitHub workflow runs.".into());
    }
    let arr = serde_json::from_str::<Vec<serde_json::Value>>(&out)
        .map_err(|e| format!("Invalid workflow run list: {e}"))?;
    Ok(arr
        .into_iter()
        .filter(|item| item.get("headSha").and_then(|s| s.as_str()) == Some(head_sha))
        .filter_map(|item| item.get("databaseId").and_then(|v| v.as_u64()))
        .collect())
}

fn find_workflow_run(
    repo: &Path,
    head_sha: &str,
    ignore_ids: &[u64],
    cancel: Option<&CancelState<'_>>,
) -> Result<Option<(u64, Option<String>)>, String> {
    let (code, out, _, timed_out) = run_capture_in_dir_c(
        repo,
        "gh",
        &[
            "run",
            "list",
            "--workflow",
            "release.yml",
            "--limit",
            "5",
            "--json",
            "databaseId,headSha,url",
        ],
        SHORT_TIMEOUT,
        cancel,
    )?;
    if timed_out || code != Some(0) {
        return Ok(None);
    }
    let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&out) else {
        return Ok(None);
    };
    for item in arr {
        if item.get("headSha").and_then(|s| s.as_str()) == Some(head_sha) {
            let Some(id) = item.get("databaseId").and_then(|v| v.as_u64()) else {
                continue;
            };
            if ignore_ids.contains(&id) {
                continue;
            }
            let url = item.get("url").and_then(|v| v.as_str()).map(str::to_string);
            return Ok(Some((id, url)));
        }
    }
    Ok(None)
}

pub(crate) fn fetch_release_details(
    repo: &Path, tag: &str, cancel: Option<&CancelState<'_>>,
) -> Result<(String, Vec<String>), String> {
    let out = checked_output(repo, "gh", &["release", "view", tag, "--json", "tagName,isDraft,url,assets"], cancel)?;
    published_release(&out, tag)
}

fn published_release(out: &str, tag: &str) -> Result<(String, Vec<String>), String> {
    #[derive(Deserialize)]
    struct Asset { name: String }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Published {
        tag_name: String,
        is_draft: bool,
        url: String,
        assets: Vec<Asset>,
    }
    let release: Published = serde_json::from_str(out)
        .map_err(|e| format!("Cannot verify published release {tag}: {e}"))?;
    if release.is_draft || release.tag_name != tag || !release.url.starts_with("https://") {
        return Err(format!("GitHub did not confirm publication of {tag}."));
    }
    let assets = release.assets.into_iter().map(|a| a.name)
        .filter(|name| !name.trim().is_empty()).collect::<Vec<_>>();
    if assets.is_empty() {
        return Err(format!("GitHub returned no assets for {tag}."));
    }
    Ok((release.url, assets))
}

pub fn diagnose_failure(error: &str, log_lines: &[String], version: &str) -> ReleaseFailureDiagnosis {
    let joined = format!("{}\n{}", log_lines.join("\n"), error);
    let lower = joined.to_ascii_lowercase();

    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let loc_re = LOC_RE.get_or_init(|| {
        Regex::new(
            r"(?i)([A-Za-z0-9_./\\-]+\.(?:ps1|rs|ts|tsx|js|mjs|json|toml|yml|yaml|py|cs|gradle|kts)):(\d+)",
        )
        .expect("valid location regex")
    });
    let location = loc_re.captures(&joined).map(|c| {
        let path = c[1].replace('\\', "/");
        let short = if let Some(idx) = path.rfind("/scripts/") {
            &path[idx + 1..]
        } else if let Some(idx) = path.rfind("/src") {
            &path[idx + 1..]
        } else {
            &path
        };
        format!("{short}:{}", &c[2])
    });

    if lower.contains("already exists on github") || lower.contains("already released") {
        return ReleaseFailureDiagnosis {
            category: "already_released".to_string(),
            summary: format!("Release v{version} already exists on GitHub. Pick a newer version."),
            location,
            fix_action: None,
            fix_label: None,
        };
    }

    static FMT_DIFF_RE: OnceLock<Regex> = OnceLock::new();
    let fmt_diff_re = FMT_DIFF_RE.get_or_init(|| {
        Regex::new(r"(?i)\bdiff in [^\n]+\.rs at line \d+").expect("valid fmt diff regex")
    });
    if lower.contains("cargo fmt failed")
        || lower.contains("cargo fmt --check")
        || fmt_diff_re.is_match(&joined)
    {
        return ReleaseFailureDiagnosis {
            category: "cargo_fmt".to_string(),
            summary: "Rust formatting check (cargo fmt) failed.".to_string(),
            location,
            fix_action: Some("cargo_fmt".to_string()),
            fix_label: Some("Run cargo fmt & Retry".to_string()),
        };
    }

    static LOCKFILE_RE: OnceLock<Regex> = OnceLock::new();
    let lockfile_re = LOCKFILE_RE.get_or_init(|| {
        Regex::new(r"(?i)lock\s*file[^\n]*needs to be updated").expect("valid lockfile regex")
    });
    if lower.contains("cannot update the lock file")
        || lower.contains("cargo.lock needs to be updated")
        || lower.contains("failed to update lockfile")
        || lockfile_re.is_match(&joined)
        || lower.contains("npm ci` can only install packages when your package.json and package-lock.json")
    {
        return ReleaseFailureDiagnosis {
            category: "lockfile".to_string(),
            summary: "Lockfile is out of sync with the manifest (--locked / npm ci failed).".to_string(),
            location,
            fix_action: Some("refresh_lockfiles".to_string()),
            fix_label: Some("Refresh lockfiles & Retry".to_string()),
        };
    }

    if lower.contains("version mismatch") || lower.contains("version files disagree") {
        return ReleaseFailureDiagnosis {
            category: "version_mismatch".to_string(),
            summary: "Version manifests do not agree.".to_string(),
            location,
            fix_action: Some("resync_versions".to_string()),
            fix_label: Some("Re-sync versions & Retry".to_string()),
        };
    }

    if lower.contains("gloria-setup --check failed") {
        return ReleaseFailureDiagnosis {
            category: "gloria_toml".to_string(),
            summary: "gloria.toml validation failed. Fix gloria.toml and retry.".to_string(),
            location,
            fix_action: None,
            fix_label: None,
        };
    }

    let best_line = log_lines
        .iter()
        .rev()
        .find(|l| {
            let t = l.trim();
            t.contains("Exception:")
                || t.contains("throw '")
                || t.contains("error[")
                || t.contains("FAILED")
                || t.contains("##[error]")
        })
        .map(|l| {
            let t = l.trim();
            if let Some((_, rest)) = t.split_once("Exception:") {
                return rest.trim().trim_matches('"').to_string();
            }
            if let Some((_, rest)) = t.split_once("##[error]") {
                return rest.trim().to_string();
            }
            t.to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| error.to_string());

    ReleaseFailureDiagnosis {
        category: "ci_error".to_string(),
        summary: best_line,
        location,
        fix_action: Some("retry".to_string()),
        fix_label: Some(format!("Retry v{version}")),
    }
}

pub fn start(app: AppHandle, req: ReleaseRequest) -> Result<ReleaseStarted, String> {
    let run_id = req.run_id.trim().to_string();
    if run_id.is_empty() {
        return Err("Missing run id.".to_string());
    }
    let repo = PathBuf::from(req.repo_path.trim());
    if !repo.is_dir() {
        return Err(format!("Repository folder '{}' does not exist.", repo.display()));
    }
    let new_version = normalize_version(&req.version);
    validate_version(&new_version)?;

    let current_pid = Arc::new(Mutex::new(None));
    let cancelled = Arc::new(AtomicBool::new(false));
    register_release(&run_id, &repo, current_pid.clone(), cancelled.clone())?;

    let sink: Sink = Arc::new(TauriSink(app));
    std::thread::spawn(move || {
        let _ = run_blocking_inner(sink, req, cancelled, current_pid, true);
    });

    Ok(ReleaseStarted {
        run_id,
        version: new_version,
    })
}

/// Runs a whole release on the calling thread and returns its outcome (also sent to `app.done`).
pub fn run_blocking(
    app: Sink,
    req: ReleaseRequest,
    cancelled: Arc<AtomicBool>,
    current_pid: Arc<Mutex<Option<u32>>>,
) -> ReleaseOutcome {
    run_blocking_inner(app, req, cancelled, current_pid, false)
}

fn run_blocking_inner(
    app: Sink,
    req: ReleaseRequest,
    cancelled: Arc<AtomicBool>,
    current_pid: Arc<Mutex<Option<u32>>>,
    already_registered: bool,
) -> ReleaseOutcome {
    let run_id = req.run_id.trim().to_string();
    let repo = PathBuf::from(req.repo_path.trim());
    let new_version = normalize_version(&req.version);
    let mut registered = already_registered;

    let note = req.note.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let run_local_check = req.run_local_check;
    let retry_same_version = req.retry_same_version;
    let pre_fix = req.pre_fix.clone();
    let watch = req.watch;

    let mut old_version: Option<String> = None;
    let mut workflow_run_id: Option<u64> = None;
    let mut run_url: Option<String> = None;
    let mut release_url: Option<String> = None;
    let mut assets: Vec<String> = Vec::new();
    let mut created_files: Vec<String> = Vec::new();
    let mut pre_fix_files: Vec<String> = Vec::new();
    let mut current_step = "preflight";
    let mut backups = Vec::new();
    let mut release_contents = HashMap::new();
    let recent = Arc::new(Mutex::new(Vec::<String>::new()));
    let cancel_state = CancelState {
        current_pid: &current_pid,
        cancelled: &cancelled,
    };

    let result: Result<(), String> = (|| {
        if !registered {
            register_release(&run_id, &repo, current_pid.clone(), cancelled.clone())?;
            registered = true;
        }
        if !repo.is_dir() {
            return Err(format!("Repository folder '{}' does not exist.", repo.display()));
        }
        validate_version(&new_version)?;
        // 1. Preflight
        emit_step(&app, &run_id, "preflight", "running", None, None);
        emit_log(&app, &run_id, "info", "Running preflight checks...".to_string());
        let mut pre = preflight(&repo)?;
        if cancelled.load(Ordering::Relaxed) {
            return Err("Cancelled.".to_string());
        }
        old_version = pre.current_version.clone();
        if !pre.blockers.is_empty() {
            return Err(pre.blockers.join(" "));
        }
        // Check whether tag v{new_version} already exists on GitHub BEFORE mutating disk via bootstrap.
        let tag = format!("v{new_version}");
        if pre.existing_tags.iter().any(|existing| existing == &tag) {
            return Err(format!("Release {tag} already exists on GitHub."));
        }
        let (code, _, err, timeout) = run_capture_in_dir_c(
            &repo, "gh", &["release", "view", &tag], SHORT_TIMEOUT, Some(&cancel_state),
        )?;
        ensure_unpublished(&tag, code, &err, timeout)?;
        if current_branch(&repo)? != "main" {
            return Err("Release branch changed during preflight.".into());
        }
        let dirty_before = porcelain_paths_c(&repo, Some(&cancel_state))?;
        protect_release_files(&dirty_before, pre.is_gloria_setup, pre_fix.as_deref() == Some("cargo_fmt"))?;
        let head_before = checked_output(&repo, "git", &["rev-parse", "HEAD"], Some(&cancel_state))?;
        if pre.needs_bootstrap && !pre.is_gloria_setup {
            emit_log(
                &app,
                &run_id,
                "info",
                "Configuring GloriaSetup (gloria.toml / release.yml)...".to_string(),
            );
            let created = bootstrap_gloria_setup(&repo, Some(&new_version))?;
            for f in &created {
                emit_log(&app, &run_id, "info", format!("Generated {f}"));
            }
            created_files.extend(created);
            pre.has_gloria_toml = repo.join("gloria.toml").is_file();
        }
        emit_step(
            &app,
            &run_id,
            "preflight",
            "done",
            Some(format!(
                "{} -> {}",
                old_version.as_deref().unwrap_or("none"),
                new_version
            )),
            None,
        );

        // Optional deterministic pre-fix before bumping/committing
        if let Some(ref fix) = pre_fix {
            match fix.as_str() {
                "cargo_fmt" => {
                    emit_log(&app, &run_id, "info", "Applying deterministic fix: cargo fmt --all...".to_string());
                    let mut fmt_dirs: Vec<PathBuf> = Vec::new();
                    if repo.join("Cargo.toml").is_file() {
                        fmt_dirs.push(repo.clone());
                    }
                    if repo.join("src-tauri/Cargo.toml").is_file() {
                        fmt_dirs.push(repo.join("src-tauri"));
                    }
                    if fmt_dirs.is_empty() {
                        fmt_dirs.push(repo.clone());
                    }
                    for fmt_dir in &fmt_dirs {
                        let code = run_streaming(
                            &app,
                            &run_id,
                            &current_pid,
                            &cancelled,
                            &recent,
                            fmt_dir,
                            "cargo",
                            &["fmt", "--all"],
                        )?;
                        if code != 0 {
                            return Err(format!("cargo fmt --all failed (exit {code})."));
                        }
                    }
                    // Only consider tracked Rust sources changed during the formatter.
                    let (code, changed, _, timeout) = run_capture_raw_in_dir(
                        &repo, "git", &["diff", "--name-only", "-z", "--", "*.rs"],
                        SHORT_TIMEOUT, Some(&cancel_state),
                    )?;
                    if timeout || code != Some(0) || changed.len() >= MAX_CAPTURE_BYTES {
                        return Err("Cannot verify formatted Rust files.".into());
                    }
                    pre_fix_files.extend(changed.split(|b| *b == 0).filter(|p| !p.is_empty())
                        .map(|p| String::from_utf8_lossy(p).into_owned()));
                }
                "refresh_lockfiles" => {
                    emit_log(&app, &run_id, "info", "Applying deterministic fix: refreshing lockfiles...".to_string());
                    for (rel_lock, dir) in [
                        ("Cargo.lock", repo.clone()),
                        ("src-tauri/Cargo.lock", repo.join("src-tauri")),
                    ] {
                        if dir.join("Cargo.lock").is_file() {
                            let code = run_streaming(
                                &app,
                                &run_id,
                                &current_pid,
                                &cancelled,
                                &recent,
                                &dir,
                                "cargo",
                                &["update", "--workspace", "--offline"],
                            )?;
                            if code != 0 {
                                return Err(format!("cargo update --workspace --offline failed (exit {code})."));
                            }
                            pre_fix_files.push(rel_lock.to_string());
                        }
                    }
                    if repo.join("package-lock.json").is_file() {
                        let code = run_streaming(
                            &app,
                            &run_id,
                            &current_pid,
                            &cancelled,
                            &recent,
                            &repo,
                            "npm",
                            &["install", "--package-lock-only", "--ignore-scripts"],
                        )?;
                        if code != 0 {
                            return Err(format!("npm install --package-lock-only failed (exit {code})."));
                        }
                        pre_fix_files.push("package-lock.json".to_string());
                    }
                }
                _ => {}
            }
        }

        // 2. Bump
        current_step = "bump";
        emit_step(&app, &run_id, "bump", "running", None, None);
        emit_log(
            &app,
            &run_id,
            "info",
            "Bumping version manifests and lockfiles...".to_string(),
        );
        let bumped = bump_version_files_c(&repo, &new_version, true, Some(&cancel_state), &mut backups)?;
        if bumped.is_empty() {
            return Err("No supported version files found to bump.".into());
        } else {
            for f in &bumped {
                emit_log(&app, &run_id, "info", format!("Bumped {f} -> {new_version}"));
            }
        }
        emit_step(
            &app,
            &run_id,
            "bump",
            "done",
            Some(format!("{} file(s)", bumped.len())),
            None,
        );

        let mut to_add = bumped;
        to_add.append(&mut created_files);
        to_add.append(&mut pre_fix_files);
        to_add.sort();
        to_add.dedup();
        for path in &to_add {
            let full = repo.join(path);
            let bytes = std::fs::read(&full).map_err(|e| format!("Cannot snapshot {path}: {e}"))?;
            release_contents.insert(full, bytes);
        }

        // 3. Validate gloria.toml (+ optional local check.bat)
        current_step = "validate";
        let check_bat = repo.join("gloriaTools/check.bat");
        let has_gloria_check = pre.has_gloria_toml && !pre.is_gloria_setup;
        if run_local_check && !check_bat.is_file() {
            return Err("The requested gloriaTools/check.bat is missing.".into());
        }
        let has_local_check = run_local_check;
        if has_gloria_check || has_local_check {
            emit_step(&app, &run_id, "validate", "running", None, None);
            if has_gloria_check {
                let code = run_streaming(
                    &app,
                    &run_id,
                    &current_pid,
                    &cancelled,
                    &recent,
                    &repo,
                    "npx",
                    &[
                        "--yes",
                        "gloria-setup@latest",
                        "--check",
                        "--manifest",
                        "gloria.toml",
                        "--version",
                        &new_version,
                    ],
                )?;
                if code != 0 {
                    return Err(format!("gloria-setup --check failed (exit {code})."));
                }
            }
            if has_local_check {
                emit_log(&app, &run_id, "info", "Running local gloriaTools/check.bat...".to_string());
                let code = run_streaming(
                    &app,
                    &run_id,
                    &current_pid,
                    &cancelled,
                    &recent,
                    &repo,
                    "cmd.exe",
                    &["/C", "gloriaTools\\check.bat"],
                )?;
                if code != 0 {
                    return Err(format!("gloriaTools/check.bat failed (exit {code})."));
                }
            }
            emit_step(&app, &run_id, "validate", "done", Some("Validated".to_string()), None);
        } else {
            emit_step(&app, &run_id, "validate", "skipped", Some("No gloria.toml".to_string()), None);
        }

        // 4. Commit & push
        current_step = "push";
        emit_step(&app, &run_id, "push", "running", None, None);
        // Never sweep new worktree changes into the release commit.
        if current_branch(&repo)? != "main"
            || checked_output(&repo, "git", &["rev-parse", "HEAD"], Some(&cancel_state))? != head_before
        {
            return Err("Branch or HEAD changed during validation. Release stopped.".into());
        }
        for (path, bytes) in &release_contents {
            if std::fs::read(path).ok().as_ref() != Some(bytes) {
                return Err(format!("{} changed during validation. Release stopped.", path.display()));
            }
        }
        // Once staging starts, never restore files underneath Git.
        backups.clear();
        if !to_add.is_empty() {
            let mut add_args: Vec<&str> = vec!["add", "--"];
            add_args.extend(to_add.iter().map(String::as_str));
            let add_code = run_streaming(&app, &run_id, &current_pid, &cancelled, &recent, &repo, "git", &add_args)?;
            if add_code != 0 {
                return Err(format!("git add failed (exit {add_code})."));
            }

            let mut diff_args: Vec<&str> = vec!["diff", "--cached", "--quiet", "--"];
            diff_args.extend(to_add.iter().map(String::as_str));
            let diff_quiet = run_capture_in_dir_c(&repo, "git", &diff_args, SHORT_TIMEOUT, Some(&cancel_state))?;
            if diff_quiet.3 || !matches!(diff_quiet.0, Some(0 | 1)) {
                return Err(format!("Cannot check staged release files: {}", diff_quiet.2));
            }
            if diff_quiet.0 == Some(1) {
                let commit_msg = if retry_same_version {
                    match pre_fix.as_deref() {
                        Some("cargo_fmt") => format!("Fix formatting so the {new_version} release builds."),
                        Some("refresh_lockfiles") => format!("Fix lockfiles so the {new_version} release builds."),
                        Some("resync_versions") => format!("Sync version manifests so the {new_version} release builds."),
                        _ => format!("Fix release build for {new_version}."),
                    }
                } else {
                    match &note {
                        Some(n) => format!("Release {new_version}: {}.", n.trim_end_matches('.')),
                        None => format!("Release {new_version}."),
                    }
                };
                let commit_msg = match (retry_same_version, &note) {
                    (true, Some(text)) => format!("{} {}", commit_msg, text),
                    _ => commit_msg,
                };
                let mut commit_args: Vec<&str> = vec!["commit", "--only", "-m", &commit_msg, "--"];
                commit_args.extend(to_add.iter().map(String::as_str));
                let c_code = run_streaming(
                    &app,
                    &run_id,
                    &current_pid,
                    &cancelled,
                    &recent,
                    &repo,
                    "git",
                    &commit_args,
                )?;
                if c_code != 0 {
                    return Err(format!("git commit failed (exit {c_code})."));
                }
            } else {
                emit_log(&app, &run_id, "info", "No release file changes to commit; pushing existing HEAD.".to_string());
            }
        } else {
            emit_log(&app, &run_id, "info", "Working tree clean; pushing existing HEAD.".to_string());
        }

        let push_code = run_streaming(
            &app,
            &run_id,
            &current_pid,
            &cancelled,
            &recent,
            &repo,
            "git",
            &["push", "origin", "main"],
        )?;
        if push_code != 0 {
            return Err(format!("git push origin main failed (exit {push_code})."));
        }
        emit_step(&app, &run_id, "push", "done", Some("origin/main".to_string()), None);

        // 5. Dispatch workflow & match headSha
        current_step = "dispatch";
        emit_step(&app, &run_id, "dispatch", "running", None, None);
        let (head_code, head_out, head_err, head_timed_out) = run_capture_in_dir_c(
            &repo,
            "git",
            &["rev-parse", "HEAD"],
            SHORT_TIMEOUT,
            Some(&cancel_state),
        )?;
        if head_timed_out {
            return Err("git rev-parse HEAD timed out.".to_string());
        }
        if head_code != Some(0) {
            return Err(format!(
                "git rev-parse HEAD failed (exit {}): {}",
                head_code.unwrap_or(-1),
                head_err.trim()
            ));
        }
        let head_sha = head_out.trim().to_string();
        if head_sha.is_empty() {
            return Err("Could not read git rev-parse HEAD.".to_string());
        }
        let prior_run_ids = existing_workflow_run_ids(&repo, &head_sha, Some(&cancel_state))?;

        let wf_code = run_streaming(
            &app,
            &run_id,
            &current_pid,
            &cancelled,
            &recent,
            &repo,
            "gh",
            &["workflow", "run", "release.yml", "--ref", "main"],
        )?;
        if wf_code != 0 {
            return Err(format!("gh workflow run failed (exit {wf_code})."));
        }

        emit_log(&app, &run_id, "info", format!("Waiting for GitHub Actions run for {}...", &head_sha[..7.min(head_sha.len())]));
        let mut found_run_id: Option<u64> = None;
        for _ in 0..15 {
            if cancelled.load(Ordering::Relaxed) {
                return Err("Cancelled.".to_string());
            }
            std::thread::sleep(Duration::from_secs(3));
            if let Some((id, url)) = find_workflow_run(&repo, &head_sha, &prior_run_ids, Some(&cancel_state))? {
                found_run_id = Some(id);
                run_url = url;
                break;
            }
        }
        let wf_run_id = found_run_id.ok_or_else(|| {
            "Timed out waiting for GitHub Actions to create the workflow run.".to_string()
        })?;
        if let Some(ref url) = run_url {
            emit_log(&app, &run_id, "info", format!("Workflow run #{wf_run_id}: {url}"));
        }
        emit_step(
            &app,
            &run_id,
            "dispatch",
            "done",
            Some(format!("#{wf_run_id}")),
            run_url.as_deref(),
        );
        workflow_run_id = Some(wf_run_id);
        if !watch {
            emit_step(
                &app,
                &run_id,
                "watch",
                "skipped",
                Some("Not watching".to_string()),
                run_url.as_deref(),
            );
            emit_step(&app, &run_id, "report", "skipped", None, run_url.as_deref());
            return Ok(());
        }

        // 6. Watch workflow
        current_step = "watch";
        emit_step(
            &app,
            &run_id,
            "watch",
            "running",
            Some("Building on GitHub Actions...".to_string()),
            run_url.as_deref(),
        );
        let wf_id_str = wf_run_id.to_string();
        let watch_code = run_streaming(
            &app,
            &run_id,
            &current_pid,
            &cancelled,
            &recent,
            &repo,
            "gh",
            &["run", "watch", &wf_id_str, "--exit-status", "--interval", "15"],
        )?;
        if watch_code != 0 {
            if let Ok((_, log_out, _, _)) = run_capture_in_dir_c(
                &repo,
                "gh",
                &["run", "view", &wf_id_str, "--log-failed"],
                SHORT_TIMEOUT,
                Some(&cancel_state),
            ) {
                let lines: Vec<&str> = log_out.lines().collect();
                let tail_start = lines.len().saturating_sub(60);
                for l in &lines[tail_start..] {
                    let cleaned = clean_log_line(l);
                    push_recent(&recent, &cleaned);
                    emit_log(&app, &run_id, "err", cleaned);
                }
            }
            return Err(format!("GitHub Actions run #{wf_run_id} failed (exit {watch_code})."));
        }
        emit_step(&app, &run_id, "watch", "done", Some("CI passed".to_string()), run_url.as_deref());

        // 7. Report live release
        current_step = "report";
        emit_step(&app, &run_id, "report", "running", None, run_url.as_deref());
        let (rel_url, rel_assets) = fetch_release_details(&repo, &tag, Some(&cancel_state))?;
        emit_log(&app, &run_id, "info", format!("Release live: {rel_url}"));
        release_url = Some(rel_url);
        assets = rel_assets;
        if !assets.is_empty() {
            emit_log(&app, &run_id, "info", format!("Assets: {}", assets.join(", ")));
        }
        if pre.is_gloria_setup {
            if let Ok((Some(0), npm_v, _, false)) = run_capture_in_dir_c(
                &repo,
                "npm",
                &["view", "gloria-setup", "version"],
                SHORT_TIMEOUT,
                Some(&cancel_state),
            ) {
                emit_log(&app, &run_id, "info", format!("npm gloria-setup: {}", npm_v.trim()));
            }
        }
        emit_step(&app, &run_id, "report", "done", Some(tag), run_url.as_deref());

        Ok(())
    })();

    if result.is_err() {
        for (path, original) in backups {
            // Restore only the exact bytes we wrote. A concurrent edit belongs to the user.
            if let Some(expected) = release_contents.get(&path) {
                if std::fs::read(&path).ok().as_ref() == Some(expected) {
                    if let Err(err) = std::fs::write(&path, original) {
                        emit_log(&app, &run_id, "err", format!("Cannot restore {}: {err}", path.display()));
                    }
                }
            }
        }
    }
    if registered {
        running()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&run_id);
    }

    let is_cancelled = cancelled.load(Ordering::Relaxed);
    let (ok, error, diagnosis) = match result {
        Ok(()) => (true, None, None),
        Err(err) => {
            let diag = if is_cancelled {
                None
            } else {
                let snapshot = recent.lock().unwrap_or_else(|e| e.into_inner()).clone();
                Some(diagnose_failure(&err, &snapshot, &new_version))
            };
            emit_step(
                &app,
                &run_id,
                current_step,
                "failed",
                Some(err.clone()),
                run_url.as_deref(),
            );
            emit_log(&app, &run_id, "err", err.clone());
            (false, Some(err), diag)
        }
    };
    let outcome = ReleaseOutcome {
        run_id,
        repo_path: repo.to_string_lossy().to_string(),
        ok,
        cancelled: !ok && is_cancelled,
        old_version,
        new_version,
        workflow_run_id,
        run_url,
        release_url,
        assets,
        error,
        diagnosis,
    };
    app.done(&outcome);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    const TEMPLATE_FIXTURE: &str = "name: Release\non:\n  workflow_dispatch:\njobs:\n  check:\n    uses: projectGloria/GloriaSetup/.github/workflows/app-check.yml@v0\n\n  build:\n    needs: check\n    runs-on: windows-latest\n    steps:\n      - uses: actions/checkout@v7\n\n      - name: Build\n        shell: pwsh\n        run: |\n          throw 'Replace this step with the app build, then copy the result into stage/'\n\n      - uses: actions/upload-artifact@v7\n\n  release:\n    uses: projectGloria/GloriaSetup/.github/workflows/app-release.yml@v0\n";

    #[test]
    fn replaces_only_top_level_json_version() {
        let raw = "{\n  \"name\": \"x\",\n  \"dependencies\": { \"a\": { \"version\": \"9.9.9\" } },\n  \"version\": \"1.0.0\"\n}\n";
        let next = replace_first_json_version(raw, "1.0.1").unwrap();
        assert!(next.contains("\"version\": \"9.9.9\""));
        assert!(next.contains("\"version\": \"1.0.1\""));
        assert_eq!(read_json_version(&next).as_deref(), Some("1.0.1"));
        assert!(replace_first_json_version("{\"a\": {\"version\": \"1\"}}", "2").is_none());
    }

    #[test]
    fn gradle_version_ignores_property_lookups() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("brain-gradle-{nanos}"));
        fs::create_dir_all(dir.join("app")).unwrap();
        let lookup = "android {\n    versionName = props.getProperty(\"versionName\")\n    runner = \"x\"\n}\n";
        fs::write(dir.join("app/build.gradle.kts"), lookup).unwrap();
        assert!(detect_version_files(&dir, false).iter().all(|(f, _)| f != "app/build.gradle.kts"));
        fs::write(dir.join("app/build.gradle.kts"), "android {\n    versionName = \"1.2.3\"\n}\n").unwrap();
        assert!(detect_version_files(&dir, false).contains(&("app/build.gradle.kts".to_string(), "1.2.3".to_string())));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn workflow_ref_check_accepts_any_ref() {
        assert!(uses_gloria_workflows("uses: projectGloria/GloriaSetup/.github/workflows/app-check.yml@v0"));
        assert!(uses_gloria_workflows("uses: projectGloria/GloriaSetup/.github/workflows/app-check.yml@main"));
        assert!(!uses_gloria_workflows("uses: actions/checkout@v4"));
    }

    #[test]
    fn extracts_custom_build_steps() {
        let raw = "on: push\njobs:\n  build:\n    steps:\n    - uses: actions/checkout@v4\n    - name: Build\n      run: |\n        dotnet publish -o stage\n    - uses: softprops/action-gh-release@v2\n      with:\n        files: x\n";
        let steps = extract_custom_build_steps(raw).unwrap();
        assert!(steps.contains("      - name: Build\n        run: |\n          dotnet publish -o stage"));
        assert!(!steps.contains("checkout"));
        assert!(!steps.contains("gh-release"));
    }

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("brain-release-test-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn suggests_next_patch_and_prerelease_versions() {
        assert_eq!(suggest_next_version(None), "0.1.0");
        assert_eq!(suggest_next_version(Some("0.4.0")), "0.4.1");
        assert_eq!(suggest_next_version(Some("v1.2.9")), "1.2.10");
        assert_eq!(suggest_next_version(Some("1.2.0-alpha.3")), "1.2.0-alpha.4");
        assert_eq!(suggest_next_version(Some("0.5.0-rc.0")), "0.5.0-rc.1");
    }

    #[test]
    fn verifies_release_metadata_before_reporting_success() {
        let live = r#"{"tagName":"v1.0.1","isDraft":false,"url":"https://example.org/release","assets":[{"name":"demo.zip"}]}"#;
        assert!(published_release(live, "v1.0.1").is_ok());
        assert!(published_release(live, "v1.0.2").is_err());
        assert!(published_release(&live.replace("false", "true"), "v1.0.1").is_err());
        assert!(published_release(&live.replace("demo.zip", ""), "v1.0.1").is_err());
        assert!(published_release(&live.replace("https://example.org/release", ""), "v1.0.1").is_err());
        assert!(published_release("{}", "v1.0.1").is_err());
    }

    #[test]
    fn only_confirmed_absence_permits_new_release() {
        assert!(ensure_unpublished("v1", Some(1), "release not found", false).is_ok());
        for (status, err, timeout) in [
            (Some(1), "authentication failed", false), (Some(0), "", false),
            (None, "", true), (Some(1), "release not found", true), (Some(1), "", false),
        ] {
            assert!(ensure_unpublished("v1", status, err, timeout).is_err());
        }
    }

    #[test]
    fn protects_existing_release_inputs_before_writes() {
        for path in ["package.json", "src-tauri/Cargo.lock", ".github/workflows/release.yml", "Gloria.toml"] {
            assert!(protect_release_files(&[path.into()], false, false).is_err());
        }
        assert!(protect_release_files(&["notes.md".into()], false, false).is_ok());
        assert!(protect_release_files(&["src/main.rs".into()], false, true).is_err());
    }

    #[test]
    fn normalizes_and_validates_versions() {
        for bad in ["1.0.1-..", "01.0.0", "1.0.0-01", "1.0.0-a.", "vv1.0.0"] {
            assert!(validate_version(&normalize_version(bad)).is_err(), "{bad}");
        }
        assert_eq!(normalize_version("  v1.2.3 "), "1.2.3");
        assert!(validate_version("1.2.3").is_ok());
        assert!(validate_version("1.2.3-alpha.1").is_ok());
        assert!(validate_version("").is_err());
        assert!(validate_version("1.2").is_err());
        assert!(validate_version("1.2.3 && calc").is_err());
    }

    #[test]
    fn bumps_tauri_and_gloria_toml_without_touching_deps() {
        let dir = make_temp_dir("tauri");
        fs::create_dir_all(dir.join("src-tauri")).unwrap();
        fs::write(
            dir.join("gloria.toml"),
            "id = \"Demo\"\nname = \"Demo\"\nversion = \"0.4.0\"\nmain_exe = \"Demo.exe\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("package.json"),
            "{\n  \"name\": \"demo\",\n  \"version\": \"0.4.0\",\n  \"dependencies\": {\n    \"react\": \"^18.0.0\"\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src-tauri/tauri.conf.json"),
            "{\n  \"productName\": \"Demo\",\n  \"version\": \"0.4.0\"\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src-tauri/Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.4.0\"\n\n[dependencies]\nserde = { version = \"1.0\" }\n",
        )
        .unwrap();

        let updated = bump_version_files(&dir, "0.4.1", false).unwrap();
        assert_eq!(
            updated,
            vec![
                "gloria.toml",
                "package.json",
                "src-tauri/tauri.conf.json",
                "src-tauri/Cargo.toml"
            ]
        );

        let cargo = read_utf8(&dir.join("src-tauri/Cargo.toml")).unwrap();
        assert!(cargo.contains("version = \"0.4.1\""));
        assert!(cargo.contains("serde = { version = \"1.0\" }"));
        assert!(read_utf8(&dir.join("gloria.toml")).unwrap().contains("version = \"0.4.1\""));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bumps_extension_manifest_with_numeric_prefix() {
        let dir = make_temp_dir("ext");
        fs::write(dir.join("package.json"), "{\"name\":\"ext\",\"version\":\"1.0.0\"}").unwrap();
        fs::write(
            dir.join("manifest.json"),
            "{\"manifest_version\": 3, \"name\": \"Ext\", \"version\": \"1.0.0\"}",
        )
        .unwrap();

        let updated = bump_version_files(&dir, "1.2.0-beta.2", false).unwrap();
        assert_eq!(updated, vec!["package.json", "manifest.json"]);
        assert!(read_utf8(&dir.join("package.json")).unwrap().contains("1.2.0-beta.2"));
        assert!(read_utf8(&dir.join("manifest.json")).unwrap().contains("\"1.2.0\""));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bumps_gloria_setup_manifests_and_readme() {
        let dir = make_temp_dir("gloriasetup");
        fs::create_dir_all(dir.join("crates/gloria-pack")).unwrap();
        fs::create_dir_all(dir.join("npm")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/gloria-pack\"]\n\n[workspace.package]\nversion = \"0.9.0\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("npm/package.json"),
            "{\n  \"name\": \"gloria-setup\",\n  \"version\": \"0.9.0\"\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("README.md"),
            "uses: projectGloria/GloriaSetup@v0.9.0\n",
        )
        .unwrap();

        let updated = bump_version_files(&dir, "0.9.1", false).unwrap();
        assert_eq!(updated, vec!["Cargo.toml", "npm/package.json", "README.md"]);
        assert!(read_utf8(&dir.join("Cargo.toml")).unwrap().contains("version = \"0.9.1\""));
        assert!(read_utf8(&dir.join("npm/package.json")).unwrap().contains("\"0.9.1\""));
        assert!(read_utf8(&dir.join("README.md")).unwrap().contains("GloriaSetup@v0.9.1"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strips_caret_escaped_ansi_codes() {
        let raw = "^[[31;1m^[[36;1m 115 | ^[[0m  throw 'Defender scan must precede'^[[0m";
        assert_eq!(
            clean_log_line(raw),
            " 115 |   throw 'Defender scan must precede'"
        );
    }

    #[test]
    fn diagnoses_known_and_custom_ci_failures() {
        let fmt_diag = diagnose_failure(
            "GitHub Actions run #1 failed",
            &["Diff in src/main.rs at line 12:".to_string(), "cargo fmt failed".to_string()],
            "0.2.0",
        );
        assert_eq!(fmt_diag.category, "cargo_fmt");
        assert_eq!(fmt_diag.fix_action.as_deref(), Some("cargo_fmt"));

        let navalia_diag = diagnose_failure(
            "GitHub Actions run #45886567484 failed (exit 1).",
            &[
                "Exception: D:\\a\\Navalia\\Navalia\\scripts\\Test-ReleaseAntivirus.ps1:115".to_string(),
                "Defender scan must precede uploading the staged app artifact.".to_string(),
            ],
            "0.2.0",
        );
        assert_eq!(navalia_diag.category, "ci_error");
        assert_eq!(navalia_diag.location.as_deref(), Some("scripts/Test-ReleaseAntivirus.ps1:115"));
        assert_eq!(navalia_diag.fix_action.as_deref(), Some("retry"));
    }

    #[test]
    fn bootstraps_tauri_repo_with_gloria_toml_and_release_yml() {
        let dir = make_temp_dir("bootstrap");
        fs::create_dir_all(dir.join("src-tauri/icons")).unwrap();
        fs::write(dir.join("src-tauri/icons/icon.ico"), "ico").unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"name":"festina-lente","version":"0.1.0","description":"Focus timer"}"#,
        )
        .unwrap();
        fs::write(dir.join("package-lock.json"), "{}").unwrap();
        fs::write(
            dir.join("src-tauri/tauri.conf.json"),
            r#"{"productName":"FestinaLente","version":"0.1.0","identifier":"com.projectgloria.festinalente"}"#,
        )
        .unwrap();
        fs::write(
            dir.join("src-tauri/Cargo.toml"),
            "[package]\nname = \"festina-lente\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let created = bootstrap_gloria_setup_with(&dir, Some("0.1.1"), Some(TEMPLATE_FIXTURE)).unwrap();
        assert_eq!(
            created,
            vec![
                "gloria.toml".to_string(),
                ".github/workflows/release.yml".to_string()
            ]
        );

        let toml_raw = read_utf8(&dir.join("gloria.toml")).unwrap();
        assert!(toml_raw.contains("version = \"0.1.1\""));
        assert!(toml_raw.contains("main_exe = \"festina-lente.exe\""));
        assert!(toml_raw.contains("icon = \"src-tauri/icons/icon.ico\""));
        assert!(toml_raw.contains("needs_webview2 = true"));
        assert!(toml_raw.contains("'%APPDATA%\\"));
        assert!(toml_raw.contains("'%LOCALAPPDATA%\\com.projectgloria.festinalente'"));

        let wf_raw = read_utf8(&dir.join(".github/workflows/release.yml")).unwrap();
        assert!(wf_raw.contains("GloriaSetup/.github/workflows/app-check.yml@v0"));
        assert!(wf_raw.contains("GloriaSetup/.github/workflows/app-release.yml@v0"));
        assert!(wf_raw.contains("festina-lente.exe"));
        // C1 regression guard: PowerShell $vars must not be stripped by Regex::replace.
        assert!(wf_raw.contains("$ErrorActionPreference = \"Stop\""));
        assert!(wf_raw.contains("$bin = 'src-tauri\\target\\release\\festina-lente.exe'"));
        assert!(wf_raw.contains("Copy-Item $bin 'stage\\festina-lente.exe'"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnose_failure_does_not_false_positive_locked_test_or_generic_diff() {
        let test_fail = diagnose_failure(
            "GitHub Actions run #9 failed (exit 1).",
            &[
                "Run cargo test --manifest-path src-tauri/Cargo.toml --locked".to_string(),
                "error[E0308]: mismatched types in src/main.rs:42".to_string(),
                "test result: FAILED. 0 passed; 1 failed".to_string(),
            ],
            "0.2.0",
        );
        assert_eq!(test_fail.category, "ci_error");
        assert_ne!(test_fail.category, "lockfile");

        let real_lockfile = diagnose_failure(
            "GitHub Actions run #10 failed (exit 1).",
            &["error: the lock file Cargo.lock needs to be updated but --locked was passed".to_string()],
            "0.2.0",
        );
        assert_eq!(real_lockfile.category, "lockfile");

        let generic_diff = diagnose_failure(
            "GitHub Actions run #11 failed (exit 1).",
            &["Found diff in snapshot output for widget test".to_string()],
            "0.2.0",
        );
        assert_eq!(generic_diff.category, "ci_error");
        assert_ne!(generic_diff.category, "cargo_fmt");
    }

    #[test]
    fn toml_escape_and_data_folders_produce_valid_toml() {
        assert_eq!(toml_escape("a\x07b\"c\\d"), "a\\u0007b\\\"c\\\\d");
        assert_eq!(toml_data_folder(r"%APPDATA%\MyApp"), r"'%APPDATA%\MyApp'");
        let quoted = toml_data_folder(r"%APPDATA%\O'Brien");
        assert_eq!(quoted, "\"%APPDATA%\\\\O'Brien\"");
        let parsed: toml::Value = format!("data_folders = [{quoted}]").parse().unwrap();
        assert_eq!(
            parsed["data_folders"][0].as_str(),
            Some(r"%APPDATA%\O'Brien")
        );
    }

    #[test]
    fn toml_scanner_handles_comments_array_tables_and_single_quotes() {
        let raw = "[package] # main crate\nname = 'demo'\nversion = '0.3.0'\n\n[[bin]]\nname = 'demo'\nversion = '9.9.9'\n";
        assert_eq!(read_toml_section_version(raw, &["package"]).as_deref(), Some("0.3.0"));
        let bumped = replace_toml_section_version(raw, &["package"], "0.3.1").unwrap();
        assert!(bumped.contains("version = '0.3.1'"));
        assert!(bumped.contains("[[bin]]\nname = 'demo'\nversion = '9.9.9'"));
    }

    #[test]
    fn parse_porcelain_z_handles_leading_spaces_and_renames() {
        let raw = b" M src/main.rs\0R  new name.rs\0old name.rs\0?? untracked.txt\0";
        assert_eq!(
            parse_porcelain_z(raw),
            vec!["src/main.rs", "new name.rs", "untracked.txt"]
        );
    }

    #[test]
    fn rejects_unsafe_artifact_names_and_excludes_git_stage_in_extension() {
        let dir = make_temp_dir("ext-safe");
        fs::write(dir.join("manifest.json"), r#"{"manifest_version":3,"version":"1.0.0"}"#).unwrap();
        assert!(build_steps_for_stack(&dir, "bad$(calc)", "ok.exe", AppStack::Extension).is_err());
        assert!(build_steps_for_stack(&dir, "OkRepo", "bad'exe.exe", AppStack::Tauri).is_err());
        let steps = build_steps_for_stack(&dir, "OkExt", "OkExt.exe", AppStack::Extension).unwrap();
        assert!(steps.contains("Where-Object { $_.Name -notin @('.git', 'stage') }"));
        assert!(steps.contains("Join-Path 'stage' ('OkExt-' + $env:VERSION + '.zip')"));
        let _ = fs::remove_dir_all(&dir);
    }
}
