//! Deterministic compiler for the two Brain-owned sections of `AGENTS.md`
//! (`## Personal Rules (Brain)` and `## Playbooks (Read Before Task)`) plus the
//! trailing `brain-sync` marker. Everything else in `AGENTS.md` (Commands,
//! Architecture, Repo Guardrails, Done Criteria) is repo knowledge written by
//! the AI and is preserved byte for byte.

use regex::Regex;
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use crate::brain_core::detect_stubs;

pub const PERSONAL_HEADING: &str = "## Personal Rules (Brain)";
pub const PLAYBOOKS_HEADING: &str = "## Playbooks (Read Before Task)";
const GUARDRAILS_PREFIX: &str = "## Repo Guardrails";
const DONE_PREFIX: &str = "## Done Criteria";

pub const KNOWN_TRAITS: &[&str] = &[
    "always",
    "desktop-gui",
    "windows-app",
    "web-ui",
    "browser-extension",
    "android-app",
    "cli-backend",
    "has-github-remote",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleMode {
    Inline,
    Reference,
}

impl RuleMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuleMode::Inline => "inline",
            RuleMode::Reference => "reference",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedFrontmatter {
    pub apply_when: Vec<String>,
    pub mode: RuleMode,
    pub trigger: Option<String>,
    pub body: String,
}

pub(crate) fn strip_md_ext(name: &str) -> &str {
    if name.to_ascii_lowercase().ends_with(".md") {
        &name[..name.len() - 3]
    } else {
        name
    }
}

#[derive(Debug, Clone)]
pub struct RuleFile {
    pub name: String,
    pub apply_when: Vec<String>,
    pub mode: RuleMode,
    pub trigger: Option<String>,
    pub title: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CompileReport {
    pub traits: Vec<String>,
    pub inline_rules: usize,
    pub playbooks: usize,
    pub overridden_topics: Vec<String>,
    pub warnings: Vec<String>,
}

fn has_dep(pkg: &serde_json::Value, names: &[&str]) -> bool {
    ["dependencies", "devDependencies", "peerDependencies"]
        .iter()
        .filter_map(|k| pkg.get(*k).and_then(|v| v.as_object()))
        .any(|deps| deps.keys().any(|k| names.iter().any(|n| k == n || k.starts_with(&format!("{n}/")))))
}

fn read_lossy(path: &Path) -> String {
    fs::read(path)
        .map(|b| crate::brain_core::decode_text(&b))
        .unwrap_or_default()
}

fn cargo_has_dep(path: &Path, names: &[&str]) -> bool {
    let raw = read_lossy(path);
    if raw.is_empty() {
        return false;
    }
    let Ok(val) = toml::from_str::<toml::Value>(raw.trim_start_matches('\u{FEFF}')) else {
        return false;
    };
    let Some(root) = val.as_table() else {
        return false;
    };
    let has_in_table = |tbl: &toml::Table| {
        tbl.keys()
            .any(|k| names.iter().any(|n| k.eq_ignore_ascii_case(n)))
    };
    if let Some(toml::Value::Table(deps)) = root.get("dependencies") {
        if has_in_table(deps) {
            return true;
        }
    }
    if let Some(toml::Value::Table(targets)) = root.get("target") {
        for target_val in targets.values() {
            if let Some(toml::Value::Table(deps)) = target_val.get("dependencies") {
                if has_in_table(deps) {
                    return true;
                }
            }
        }
    }
    false
}

fn gradle_is_android(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let raw = read_lossy(path);
    raw.contains("com.android.application")
        || raw.contains("com.android.library")
        || raw.contains("android {")
}

/// Read-only resolution of `.git/config` supporting standard repos, worktrees (`commondir`),
/// and submodules (`gitdir:`).
fn read_git_config(repo: &Path) -> String {
    let git_entry = repo.join(".git");
    if git_entry.is_dir() {
        return read_lossy(&git_entry.join("config"));
    }
    if !git_entry.is_file() {
        return String::new();
    }
    let content = read_lossy(&git_entry);
    let Some(first_line) = content.lines().find(|l| !l.trim().is_empty()) else {
        return String::new();
    };
    let Some(raw_gitdir) = first_line.trim().strip_prefix("gitdir:").map(str::trim) else {
        return String::new();
    };
    if raw_gitdir.is_empty() {
        return String::new();
    }
    let raw_path = Path::new(raw_gitdir);
    let gitdir = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        repo.join(raw_path)
    };
    if !gitdir.is_dir() || !gitdir.join("HEAD").is_file() {
        return String::new();
    }
    let commondir_file = gitdir.join("commondir");
    if commondir_file.is_file() {
        let common_raw = read_lossy(&commondir_file);
        if let Some(common_line) = common_raw.lines().find(|l| !l.trim().is_empty()).map(str::trim) {
            let common_path = Path::new(common_line);
            let common_dir = if common_path.is_absolute() {
                common_path.to_path_buf()
            } else {
                gitdir.join(common_path)
            };
            if common_dir.join("config").is_file() {
                return read_lossy(&common_dir.join("config"));
            }
        }
    }
    read_lossy(&gitdir.join("config"))
}

/// Traits are plain filesystem facts so the same repo always compiles the same way.
pub fn detect_traits(repo: &Path) -> BTreeSet<String> {
    let mut t = BTreeSet::new();
    t.insert("always".to_string());

    let pkg: serde_json::Value = serde_json::from_str(
        read_lossy(&repo.join("package.json")).trim_start_matches('\u{FEFF}'),
    )
    .unwrap_or(serde_json::Value::Null);
    let pyproject = read_lossy(&repo.join("pyproject.toml")).to_ascii_lowercase();
    let requirements = read_lossy(&repo.join("requirements.txt")).to_ascii_lowercase();
    let cargo_paths = [repo.join("Cargo.toml"), repo.join("src-tauri").join("Cargo.toml")];

    let has_tauri = repo.join("src-tauri").is_dir();
    let has_electron = has_dep(&pkg, &["electron"]);
    let py_gui = ["pyside6", "pyside2", "pyqt5", "pyqt6", "tkinter", "customtkinter"]
        .iter()
        .any(|n| pyproject.contains(n) || requirements.contains(n));
    let has_csproj = dir_has_ext(repo, "csproj");
    let dotnet_gui = has_csproj && {
        let mut found = false;
        if let Ok(entries) = fs::read_dir(repo) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("csproj")) {
                    let c = read_lossy(&p);
                    if c.contains("UseWPF") || c.contains("UseWindowsForms") || c.contains("WindowsAppSDK") {
                        found = true;
                    }
                }
            }
        }
        found
    };
    let native_gui = cargo_paths
        .iter()
        .any(|p| cargo_has_dep(p, &["eframe", "egui", "iced", "slint", "winit"]));
    if has_tauri || has_electron || py_gui || dotnet_gui || native_gui {
        t.insert("desktop-gui".to_string());
    }

    let cargo_windows = cargo_paths
        .iter()
        .any(|p| cargo_has_dep(p, &["windows", "windows-sys", "winapi"]));
    if has_tauri
        || repo.join("gloria.toml").is_file()
        || dir_has_ext(repo, "iss")
        || has_csproj
        || cargo_windows
    {
        t.insert("windows-app".to_string());
    }

    let manifest = read_lossy(&repo.join("manifest.json"));
    if manifest.contains("\"manifest_version\"") {
        t.insert("browser-extension".to_string());
    }

    if has_dep(&pkg, &["react", "vue", "svelte", "next", "vite", "preact", "solid-js", "@angular/core"])
        || repo.join("index.html").is_file()
    {
        t.insert("web-ui".to_string());
    }

    let is_android = repo.join("app").join("src").join("main").join("AndroidManifest.xml").is_file()
        || repo.join("AndroidManifest.xml").is_file()
        || gradle_is_android(&repo.join("build.gradle"))
        || gradle_is_android(&repo.join("build.gradle.kts"))
        || gradle_is_android(&repo.join("app").join("build.gradle"))
        || gradle_is_android(&repo.join("app").join("build.gradle.kts"));
    if is_android {
        t.insert("android-app".to_string());
    }

    let gui = ["desktop-gui", "web-ui", "browser-extension", "android-app"];
    if !gui.iter().any(|g| t.contains(*g)) {
        t.insert("cli-backend".to_string());
    }

    let git_config = read_git_config(repo).to_ascii_lowercase();
    if repo.join(".github").is_dir() || git_config.contains("github.com") {
        t.insert("has-github-remote".to_string());
    }
    t
}

fn dir_has_ext(dir: &Path, ext: &str) -> bool {
    fs::read_dir(dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                e.path()
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case(ext))
            })
        })
        .unwrap_or(false)
}

fn split_list(v: &str) -> Vec<String> {
    v.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|s| {
            s.trim()
                .trim_matches(['"', '\''])
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn strip_quotes(v: &str) -> &str {
    v.trim().trim_matches(['"', '\'']).trim()
}

/// Canonical frontmatter parser shared by `compile.rs` and `rules.rs`.
pub(crate) fn parse_rule_frontmatter(raw: &str) -> ParsedFrontmatter {
    let text = raw
        .strip_prefix('\u{FEFF}')
        .unwrap_or(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let mut apply_when: Vec<String> = Vec::new();
    let mut mode: Option<RuleMode> = None;
    let mut trigger: Option<String> = None;
    let mut body = text.as_str();

    if let Some(rest) = text.strip_prefix("---\n") {
        let mut fm_lines = Vec::new();
        let mut body_start = None;
        let mut offset = 0usize;
        for line in rest.split_inclusive('\n') {
            offset += line.len();
            if line.trim_end_matches('\n') == "---" {
                body_start = Some(offset);
                break;
            }
            fm_lines.push(line.trim_end_matches('\n'));
        }
        if let Some(start) = body_start {
            body = &rest[start..];
            for line in fm_lines {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let Some((k, v)) = trimmed.split_once(':') else {
                    continue;
                };
                match k.trim().to_ascii_lowercase().as_str() {
                    "apply_when" => apply_when = split_list(v),
                    "mode" => {
                        let cleaned = strip_quotes(v);
                        if !cleaned.is_empty() {
                            mode = Some(if cleaned.eq_ignore_ascii_case("reference") {
                                RuleMode::Reference
                            } else {
                                RuleMode::Inline
                            });
                        }
                    }
                    "trigger" => {
                        let cleaned = strip_quotes(v);
                        if !cleaned.is_empty() {
                            trigger = Some(cleaned.to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if apply_when.is_empty() {
        apply_when.push("always".to_string());
    }
    let non_empty_lines = body.lines().filter(|l| !l.trim().is_empty()).count();
    let mode = mode.unwrap_or(if non_empty_lines <= 15 {
        RuleMode::Inline
    } else {
        RuleMode::Reference
    });

    ParsedFrontmatter {
        apply_when,
        mode,
        trigger,
        body: body.to_string(),
    }
}

#[derive(Default)]
struct FenceState {
    active: Option<(char, usize)>,
}

impl FenceState {
    /// Updates fence state for `line` and returns `true` if `line` is a fence
    /// delimiter or lies inside an open fenced code block.
    fn step(&mut self, line: &str) -> bool {
        let trimmed = line.trim_start();
        if let Some((ch, min_len)) = self.active {
            if trimmed.starts_with(ch) {
                let count = trimmed.bytes().take_while(|&b| b == ch as u8).count();
                if count >= min_len && trimmed[count..].trim().is_empty() {
                    self.active = None;
                }
            }
            return true;
        }
        if let Some(first) = trimmed.chars().next() {
            if first == '`' || first == '~' {
                let count = trimmed.bytes().take_while(|&b| b == first as u8).count();
                if count >= 3 {
                    let info = &trimmed[count..];
                    if first == '~' || !info.contains('`') {
                        self.active = Some((first, count));
                        return true;
                    }
                }
            }
        }
        false
    }

    fn is_open(&self) -> bool {
        self.active.is_some()
    }
}

pub fn parse_rule(name: &str, raw: &str) -> RuleFile {
    let fm = parse_rule_frontmatter(raw);
    let body = fm.body.trim_matches('\n').to_string();
    let mut fence = FenceState::default();
    let title = body.lines().find_map(|l| {
        if fence.step(l) {
            return None;
        }
        l.strip_prefix("# ").map(|t| t.trim().to_string())
    });

    RuleFile {
        name: name.to_string(),
        apply_when: fm.apply_when,
        mode: fm.mode,
        trigger: fm.trigger,
        title,
        body,
    }
}

/// Top-level `- ` bullets with their indented continuation lines, ignoring
/// fenced code blocks (` ``` ` / `~~~`).
fn bullets(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut fence = FenceState::default();
    let mut bullet_fence = false;
    for line in body.lines() {
        let was_open = fence.is_open();
        let is_fence_or_inside = fence.step(line);
        if is_fence_or_inside {
            if !was_open {
                if (line.starts_with(' ') || line.starts_with('\t'))
                    && out.last().is_some_and(|s| !s.is_empty())
                {
                    bullet_fence = true;
                    if let Some(last) = out.last_mut() {
                        last.push('\n');
                        last.push_str(line.trim_end());
                    }
                } else {
                    bullet_fence = false;
                    if out.last().is_some_and(|s| !s.is_empty()) {
                        out.push(String::new());
                    }
                }
            } else {
                if bullet_fence {
                    if let Some(last) = out.last_mut() {
                        last.push('\n');
                        last.push_str(line.trim_end());
                    }
                }
                if !fence.is_open() {
                    bullet_fence = false;
                }
            }
            continue;
        }
        if line.starts_with("- ") {
            out.push(line.trim_end().to_string());
        } else if let Some(last) = out.last_mut().filter(|s| !s.is_empty()) {
            if line.starts_with(' ') || line.starts_with('\t') {
                if !line.trim().is_empty() {
                    last.push('\n');
                    last.push_str(line.trim_end());
                }
            } else if !line.trim().is_empty() {
                // A heading or paragraph ends the bullet list item.
                out.push(String::new());
            }
        }
    }
    out.retain(|b| !b.is_empty());
    out
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^- \[([A-Za-z0-9_, -]+)\][ \t]+").expect("valid tag regex"))
}

pub fn topic_of(bullet: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^- (?:\[[^\]]+\][ \t]+)?\*\*([^*\n]+?):?\*\*").expect("valid topic regex")
    });
    re.captures(bullet)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().trim_end_matches(':').trim().to_ascii_lowercase())
}

fn matches(conds: &[String], traits: &BTreeSet<String>) -> bool {
    conds.iter().any(|c| c == "always" || traits.contains(c))
}

fn section_bounds(lines: &[&str], pred: impl Fn(&str) -> bool) -> Option<(usize, usize)> {
    let mut fence = FenceState::default();
    let mut start = None;
    for (idx, line) in lines.iter().enumerate() {
        if fence.step(line) {
            continue;
        }
        if let Some(first) = start {
            if line.starts_with("## ") || is_marker_line(line) {
                return Some((first, idx));
            }
        } else if pred(line.trim_end()) {
            start = Some(idx);
        }
    }
    start.map(|s| (s, lines.len()))
}

fn find_outside_fence(lines: &[&str], pred: impl Fn(&str) -> bool) -> Option<usize> {
    let mut fence = FenceState::default();
    for (idx, line) in lines.iter().enumerate() {
        if fence.step(line) {
            continue;
        }
        if pred(line) {
            return Some(idx);
        }
    }
    None
}

pub fn is_marker_line(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*<!--\s*brain-sync:").expect("valid marker regex"))
        .is_match(line)
}

fn guardrail_topics(agents: &str) -> BTreeSet<String> {
    let lines: Vec<&str> = agents.lines().collect();
    let Some((s, e)) = section_bounds(&lines, |l| l.starts_with(GUARDRAILS_PREFIX)) else {
        return BTreeSet::new();
    };
    let mut fence = FenceState::default();
    lines[s + 1..e]
        .iter()
        .copied()
        .filter(|&l| !fence.step(l))
        .filter_map(topic_of)
        .collect()
}

fn pointer_title(rule: &RuleFile) -> String {
    let raw = rule.title.clone().unwrap_or_else(|| {
        strip_md_ext(&rule.name)
            .split(['-', '_'])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    });
    // "Building & Packaging (GloriaSetup)" -> "Building & Packaging"
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\s*\([^)]*\)\s*$").expect("valid paren regex"));
    re.replace(&raw, "").trim().to_string()
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Builds the inline bullets and playbook pointers for `traits`, dropping any brain
/// bullet whose `**Topic:**` the repo's own guardrails already define.
pub fn compile_rules(
    rules: &[RuleFile],
    traits: &BTreeSet<String>,
    override_topics: &BTreeSet<String>,
    report: &mut CompileReport,
) -> (Vec<String>, Vec<String>) {
    let mut sorted: Vec<&RuleFile> = rules.iter().collect();
    sorted.sort_by_key(|a| a.name.to_ascii_lowercase());
    let tag = tag_re();
    let mut inline = Vec::new();
    let mut pointers = Vec::new();

    for rule in sorted {
        for c in &rule.apply_when {
            if !KNOWN_TRAITS.contains(&c.as_str()) {
                report
                    .warnings
                    .push(format!("{}: unknown apply_when trait '{c}'", rule.name));
            }
        }
        let file_match = matches(&rule.apply_when, traits);
        match rule.mode {
            RuleMode::Inline => {
                for b in bullets(&rule.body) {
                    let (keep, text) = match tag.captures(&b) {
                        Some(c) => {
                            let conds = split_list(&c[1]);
                            for cond in &conds {
                                if !KNOWN_TRAITS.contains(&cond.as_str()) {
                                    report.warnings.push(format!(
                                        "{}: unknown bullet trait '{cond}'",
                                        rule.name
                                    ));
                                }
                            }
                            let rest = format!("- {}", &b[c.get(0).unwrap().end()..]);
                            (file_match && matches(&conds, traits), rest)
                        }
                        None => (file_match, b.clone()),
                    };
                    let first = text.lines().next().unwrap_or_default();
                    if !detect_stubs(first).is_empty() {
                        continue;
                    }
                    if !keep {
                        continue;
                    }
                    if let Some(topic) = topic_of(&text) {
                        if override_topics.contains(&topic) {
                            report.overridden_topics.push(topic);
                            continue;
                        }
                    }
                    inline.push(text);
                }
            }
            RuleMode::Reference => {
                if !file_match {
                    continue;
                }
                let all = bullets(&rule.body);
                let filled = all
                    .iter()
                    .filter(|b| {
                        let first = b.lines().next().unwrap_or_default();
                        let stripped = match tag.captures(first) {
                            Some(c) => format!("- {}", &first[c.get(0).unwrap().end()..]),
                            None => first.to_string(),
                        };
                        detect_stubs(&stripped).is_empty()
                    })
                    .count();
                if filled == 0 && (!all.is_empty() || rule.body.trim().is_empty()) {
                    continue;
                }
                let title = pointer_title(rule);
                if override_topics.contains(&title.to_ascii_lowercase()) {
                    report.overridden_topics.push(title.to_ascii_lowercase());
                    continue;
                }
                let trigger = rule
                    .trigger
                    .as_deref()
                    .map(|t| lower_first(t.trim().trim_end_matches('.')))
                    .unwrap_or_else(|| "before working in this area".to_string());
                pointers.push(format!(
                    "- **{title}:** Read `.brain/{}` {trigger}.",
                    rule.name
                ));
            }
        }
    }
    report.inline_rules = inline.len();
    report.playbooks = pointers.len();
    (inline, pointers)
}

fn replace_section(lines: &mut Vec<String>, heading_prefix: &str, default_heading: &str, items: &[String]) {
    let view: Vec<&str> = lines.iter().map(String::as_str).collect();
    let bounds = section_bounds(&view, |l| l.starts_with(heading_prefix));
    let mut block: Vec<String> = Vec::new();
    if !items.is_empty() {
        let heading = bounds
            .map(|(s, _)| lines[s].trim_end().to_string())
            .unwrap_or_else(|| default_heading.to_string());
        block.push(heading);
        for it in items {
            block.extend(it.lines().map(str::to_string));
        }
        block.push(String::new());
    }

    match bounds {
        Some((s, e)) => {
            lines.splice(s..e, block);
        }
        None if !block.is_empty() => {
            let view: Vec<&str> = lines.iter().map(String::as_str).collect();
            let at = find_outside_fence(&view, |l| l.starts_with(GUARDRAILS_PREFIX))
                .or_else(|| find_outside_fence(&view, |l| l.starts_with(DONE_PREFIX)))
                .or_else(|| find_outside_fence(&view, is_marker_line))
                .unwrap_or(view.len());
            if at > 0 && !lines[at - 1].trim().is_empty() {
                block.insert(0, String::new());
            }
            lines.splice(at..at, block);
        }
        None => {}
    }
}

/// Rewrites the Brain-owned sections and the marker of an `AGENTS.md` text.
/// Returns the new text (LF) — the caller decides on line endings.
pub fn compile_agents_text(
    agents: &str,
    rules: &[RuleFile],
    traits: &BTreeSet<String>,
    marker: &str,
    report: &mut CompileReport,
) -> String {
    let norm = agents
        .trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let overrides = guardrail_topics(&norm);
    let (inline, pointers) = compile_rules(rules, traits, &overrides, report);
    report.traits = traits.iter().cloned().collect();

    let mut fence = FenceState::default();
    let mut lines: Vec<String> = Vec::new();
    for l in norm.lines() {
        let in_fence = fence.step(l);
        if !in_fence && is_marker_line(l) {
            continue;
        }
        lines.push(l.to_string());
    }
    replace_section(&mut lines, "## Personal Rules", PERSONAL_HEADING, &inline);
    replace_section(&mut lines, "## Playbooks", PLAYBOOKS_HEADING, &pointers);

    // Collapse runs of blank lines and trim the end, then append the marker.
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 2);
    for l in lines {
        if l.trim().is_empty() && out.last().is_some_and(|p: &String| p.trim().is_empty()) {
            continue;
        }
        out.push(l);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.push(String::new());
    out.push(marker.to_string());
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traits(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tags_traits_stubs_and_overrides() {
        let ui = parse_rule(
            "ui.md",
            "---\napply_when: desktop-gui, web-ui\nmode: inline\n---\n- [desktop-gui] **Chrome:** frameless\n- **Scrollbars:** thin\n- **Empty:** <fill>\n",
        );
        let wf = parse_rule("workflow.md", "---\napply_when: always\nmode: inline\n---\n- **Git Branching:** main\n- **Versioning:** later\n  continued\n");
        let refr = parse_rule(
            "build.md",
            "---\napply_when: windows-app\nmode: reference\ntrigger: Before packaging\n---\n# Building & Packaging (GloriaSetup)\n- **A:** b\n",
        );
        let stub_ref = parse_rule("stub.md", "---\nmode: reference\n---\n# Stub\n- **X:** <todo>\n");
        let rules = vec![ui, wf, refr, stub_ref];

        let mut rep = CompileReport::default();
        let overrides: BTreeSet<String> = ["versioning".to_string()].into_iter().collect();
        let (inline, ptr) = compile_rules(&rules, &traits(&["always", "web-ui", "windows-app"]), &overrides, &mut rep);
        assert_eq!(inline, vec!["- **Scrollbars:** thin", "- **Git Branching:** main"]);
        assert_eq!(
            ptr,
            vec!["- **Building & Packaging:** Read `.brain/build.md` before packaging."]
        );
        assert_eq!(rep.overridden_topics, vec!["versioning"]);

        let (inline, _) = compile_rules(&rules, &traits(&["always", "desktop-gui"]), &BTreeSet::new(), &mut rep);
        assert_eq!(inline[0], "- **Chrome:** frameless");
        assert_eq!(inline[3], "- **Versioning:** later\n  continued");
    }

    #[test]
    fn compile_replaces_sections_and_marker_idempotently() {
        let agents = "# AGENTS.md — X\r\n\r\n## Commands\r\n- run\r\n\r\n## Personal Rules (Brain)\r\n- **Old:** gone\r\n\r\n## Repo Guardrails & Gotchas\r\n- **Git Branching:** repo wins\r\n\r\n## Done Criteria\r\n- tests\r\n\r\n<!-- brain-sync: aaaaaaaaaaaa -->\r\n";
        let rules = vec![
            parse_rule("workflow.md", "- **Git Branching:** main\n- **Commit:** plain\n"),
            parse_rule(
                "gh.md",
                "---\napply_when: always\nmode: reference\ntrigger: Before CI work\n---\n# GitHub Actions\n- **x:** y\n",
            ),
        ];
        let mut rep = CompileReport::default();
        let t = traits(&["always"]);
        let out = compile_agents_text(agents, &rules, &t, "<!-- brain-sync: bbbbbbbbbbbb repo: cccccccccccc -->", &mut rep);
        assert!(out.contains("## Personal Rules (Brain)\n- **Commit:** plain\n\n## Playbooks (Read Before Task)\n- **GitHub Actions:** Read `.brain/gh.md` before CI work.\n\n## Repo Guardrails"));
        assert!(!out.contains("Old"));
        assert!(!out.contains("aaaaaaaaaaaa"));
        assert!(out.ends_with("- tests\n\n<!-- brain-sync: bbbbbbbbbbbb repo: cccccccccccc -->\n"));
        let again = compile_agents_text(&out, &rules, &t, "<!-- brain-sync: bbbbbbbbbbbb repo: cccccccccccc -->", &mut rep);
        assert_eq!(out, again);
    }

    #[test]
    fn frontmatter_empty_quotes_and_defaults() {
        let empty_fm = parse_rule("x.MD", "\u{FEFF}---\r\n---\r\n- **A:** b\r\n");
        assert_eq!(empty_fm.apply_when, vec!["always"]);
        assert_eq!(empty_fm.mode, RuleMode::Inline);
        assert_eq!(pointer_title(&empty_fm), "X");

        let quoted = parse_rule(
            "q.md",
            "---\napply_when: []\nmode: 'reference'\ntrigger: 'Before deploy'\n---\n- **A:** b\n",
        );
        assert_eq!(quoted.apply_when, vec!["always"]);
        assert_eq!(quoted.mode, RuleMode::Reference);
        assert_eq!(quoted.trigger.as_deref(), Some("Before deploy"));
    }

    #[test]
    fn tagged_stub_is_skipped_and_file_apply_when_intersects_bullet_tag() {
        let rule = parse_rule(
            "ui.md",
            "---\napply_when: desktop-gui\nmode: inline\n---\n- [desktop-gui] **Empty:** <fill>\n- [web-ui] **WebOnly:** hidden\n- [typo-trait] **Bad:** warn\n",
        );
        let mut rep = CompileReport::default();
        let (inline, _) = compile_rules(
            std::slice::from_ref(&rule),
            &traits(&["always", "web-ui"]),
            &BTreeSet::new(),
            &mut rep,
        );
        assert!(inline.is_empty());
        assert!(rep.warnings.iter().any(|w| w.contains("typo-trait")));

        let mut rep2 = CompileReport::default();
        let (inline2, _) = compile_rules(
            &[rule],
            &traits(&["always", "desktop-gui"]),
            &BTreeSet::new(),
            &mut rep2,
        );
        assert!(inline2.is_empty());
    }

    #[test]
    fn fenced_code_blocks_do_not_corrupt_bullets_sections_or_markers() {
        let rule = parse_rule(
            "code.md",
            "---\napply_when: always\nmode: inline\n---\n```markdown\n- **Fake:** inside fence\n```\n- **Real:** outside fence\n",
        );
        let mut rep = CompileReport::default();
        let (inline, _) = compile_rules(&[rule], &traits(&["always"]), &BTreeSet::new(), &mut rep);
        assert_eq!(inline, vec!["- **Real:** outside fence"]);

        let agents = "# AGENTS.md\n\n## Commands\n```md\n## Personal Rules (Brain)\n<!-- brain-sync: 111111111111 -->\n```\n\n## Done Criteria\n- ok\n\n<!-- brain-sync: aaaaaaaaaaaa -->\n";
        let rules = vec![parse_rule("w.md", "- **Rule:** value\n")];
        let out = compile_agents_text(
            agents,
            &rules,
            &traits(&["always"]),
            "<!-- brain-sync: bbbbbbbbbbbb -->",
            &mut rep,
        );
        assert!(out.contains("```md\n## Personal Rules (Brain)\n<!-- brain-sync: 111111111111 -->\n```"));
        assert!(out.contains("## Personal Rules (Brain)\n- **Rule:** value\n"));
        assert!(out.ends_with("<!-- brain-sync: bbbbbbbbbbbb -->\n"));
    }
}
