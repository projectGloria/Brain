//! Skills have one source each: `<brain repo>/skills/<name>/` (SKILL.md plus any
//! extra files). `gloria-init-brain` has no folder of its own; it is rendered from
//! `brain/init.md`. Install renders a copy per tool (Claude Code, Codex,
//! Antigravity), copies whole skill folders and prunes `gloria-*` skills that no
//! longer exist in the repo.

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::brain_core::{is_safe_file_name, normalize_text, read_utf8, write_utf8_no_bom};
use crate::rules::slice_from_non_negotiable_heading;

pub const INIT_SKILL: &str = "gloria-init-brain";
/// Only skills in this namespace are ever pruned from the tool folders, so skills
/// the user installed from elsewhere are never touched.
const MANAGED_PREFIX: &str = "gloria-";
const LEGACY_SKILLS: &[&str] = &[
    "init-brain",
    "monjita-init-brain",
    "monjita-github-release",
    "monjita-github-repo-about",
    "monjita-github-repo-readme",
];

#[derive(Debug, Clone, Serialize)]
pub struct SkillEntry {
    pub tool: String,
    pub tool_label: String,
    pub skill_name: String,
    pub is_generated: bool,
    pub repo_path: String,
    pub installed_path: String,
    pub status: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SkillInstallReport {
    pub installed: usize,
    pub pruned: Vec<String>,
}

pub fn tool_targets() -> Result<Vec<(&'static str, &'static str, PathBuf)>, String> {
    let home = dirs::home_dir().ok_or_else(|| "Could not resolve user home directory".to_string())?;
    Ok(vec![
        ("claude-code", "Claude Code", home.join(".claude").join("skills")),
        ("codex", "Codex", home.join(".agents").join("skills")),
        (
            "antigravity",
            "Antigravity",
            home.join(".gemini").join("config").join("skills"),
        ),
    ])
}

fn tool_label(tool: &str) -> Option<&'static str> {
    match tool.to_ascii_lowercase().as_str() {
        "claude-code" => Some("Claude Code"),
        "codex" => Some("Codex"),
        "antigravity" => Some("Antigravity"),
        _ => None,
    }
}

/// Names of the source skill folders (`skills/<name>/SKILL.md`), sorted.
/// Propagates `read_dir` errors so callers never prune on transient I/O failures.
pub fn source_skills(repo_root: &Path) -> Result<Vec<String>, String> {
    let skills_dir = repo_root.join("skills");
    if !skills_dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&skills_dir)
        .map_err(|e| format!("Failed to read '{}': {e}", skills_dir.display()))?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|e| format!("Failed to read entry in '{}': {e}", skills_dir.display()))?;
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let p = entry.path();
        if !p.join("SKILL.md").is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.eq_ignore_ascii_case(INIT_SKILL) || tool_label(name).is_some() {
            continue;
        }
        out.push(name.to_string());
    }
    out.sort();
    Ok(out)
}

/// The `gloria-init-brain/SKILL.md` text for `tool`, rendered from `brain/init.md`.
pub fn render_init_skill(repo_root: &Path, tool: &str) -> Result<Option<String>, String> {
    let init_path = repo_root.join("brain").join("init.md");
    if !init_path.is_file() {
        return Ok(None);
    }
    let raw = read_utf8(&init_path)?;
    let Some(body) = slice_from_non_negotiable_heading(&raw) else {
        return Err(format!(
            "Could not find '## Non-Negotiable Rules' in {}",
            init_path.display()
        ));
    };

    let std_header = concat!(
        "---\n",
        "name: gloria-init-brain\n",
        "description: \u{E800} Generate, bootstrap, refresh, or update AGENTS.md: the Brain CLI compiles personal rules from .brain/*.md and the marker; you write only the repo-specific sections. Use ONLY when the user explicitly asks to run gloria-init-brain, init-brain, bootstrap or refresh project context, learn/persist a rule, or check whether AGENTS.md is stale. Do not use for ordinary coding tasks.\n",
        "---\n",
        "# \u{E800} gloria-init-brain — Project Context & Brain Compiler\n\n",
        "User arguments: any text the user typed when invoking this skill (e.g. `check`, `learn <rule>`, or a short project description such as \"Tauri desktop app for X\").\n\n",
    );
    let claude_header = concat!(
        "---\n",
        "name: gloria-init-brain\n",
        "description: \u{E800} Generate, bootstrap, refresh, or update AGENTS.md: the Brain CLI compiles personal rules from .brain/*.md and the marker; you write only the repo-specific sections. Run only when the user explicitly asks for gloria-init-brain, init-brain, to bootstrap or refresh project context, to learn/persist a rule, or to check whether AGENTS.md is stale.\n",
        "argument-hint: \"[check] | [learn <rule>] | [short project description for bootstrap]\"\n",
        "disable-model-invocation: true\n",
        "---\n",
        "# \u{E800} /gloria-init-brain — Project Context & Brain Compiler\n\n",
        "User arguments: `$ARGUMENTS`\n\n",
    );

    Ok(Some(if tool.eq_ignore_ascii_case("claude-code") {
        format!("{claude_header}{body}")
    } else {
        format!("{std_header}{body}")
    }))
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Failed to create '{}': {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("Failed to read '{}': {e}", src.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("Failed to read entry in '{}': {e}", src.display()))?;
        let p = entry.path();
        let ft = entry
            .file_type()
            .map_err(|e| format!("Failed to inspect '{}': {e}", p.display()))?;
        if ft.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir(&p, &target)?;
        } else if ft.is_file() {
            fs::copy(&p, &target).map_err(|e| {
                format!("Failed to copy '{}' to '{}': {e}", p.display(), target.display())
            })?;
        }
    }
    Ok(())
}

/// Atomically replaces `<install_root>/<name>` with a prepared staging folder,
/// backing up the existing folder first and rolling back if moving into place fails.
fn install_one(repo_root: &Path, tool: &str, install_root: &Path, name: &str) -> Result<(), String> {
    static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);
    let dst = install_root.join(name);
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stage = install_root.join(format!(".{name}.brain-stage-{pid}-{seq}"));
    let backup = install_root.join(format!(".{name}.brain-bak-{pid}-{seq}"));

    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }

    if name.eq_ignore_ascii_case(INIT_SKILL) {
        let rendered = render_init_skill(repo_root, tool)?;
        let Some(text) = rendered else {
            if dst.exists() {
                fs::remove_dir_all(&dst)
                    .map_err(|e| format!("Failed to remove '{}': {e}", dst.display()))?;
            }
            return Ok(());
        };
        if let Err(e) = write_utf8_no_bom(&stage.join("SKILL.md"), &text) {
            let _ = fs::remove_dir_all(&stage);
            return Err(e);
        }
    } else {
        let src = repo_root.join("skills").join(name);
        if !src.is_dir() {
            return Err(format!("Source skill folder '{}' does not exist", src.display()));
        }
        if let Err(e) = copy_dir(&src, &stage) {
            let _ = fs::remove_dir_all(&stage);
            return Err(e);
        }
    }

    let had_dst = fs::symlink_metadata(&dst).is_ok();
    if had_dst {
        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        if let Err(e) = fs::rename(&dst, &backup) {
            let _ = fs::remove_dir_all(&stage);
            return Err(format!("Failed to back up '{}' before replacing: {e}", dst.display()));
        }
    }
    if let Err(e) = fs::rename(&stage, &dst) {
        let _ = fs::remove_dir_all(&stage);
        if had_dst {
            let _ = fs::rename(&backup, &dst);
        }
        return Err(format!("Failed to move '{}' into place: {e}", dst.display()));
    }
    if had_dst {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

/// Installs every skill into every tool folder and prunes managed skills that are gone.
pub fn install_all(repo_root: &Path) -> Result<SkillInstallReport, String> {
    let mut names = source_skills(repo_root)?;
    if repo_root.join("brain").join("init.md").is_file() {
        names.push(INIT_SKILL.to_string());
    }
    let wanted: BTreeSet<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let mut report = SkillInstallReport::default();

    for (tool, _, root) in tool_targets()? {
        fs::create_dir_all(&root).map_err(|e| format!("Failed to create '{}': {e}", root.display()))?;
        for legacy in LEGACY_SKILLS {
            let old = root.join(legacy);
            if old.exists() && fs::remove_dir_all(&old).is_ok() {
                report.pruned.push(format!("{tool}/{legacy}"));
            }
        }
        let entries = fs::read_dir(&root)
            .map_err(|e| format!("Failed to read '{}': {e}", root.display()))?;
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let Some(n) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let lower = n.to_ascii_lowercase();
            if lower.starts_with(MANAGED_PREFIX) && !wanted.contains(&lower) {
                fs::remove_dir_all(e.path())
                    .map_err(|err| format!("Failed to prune '{}': {err}", e.path().display()))?;
                report.pruned.push(format!("{tool}/{n}"));
            }
        }
        for name in &names {
            install_one(repo_root, tool, &root, name)?;
            report.installed += 1;
        }
    }
    Ok(report)
}

fn status_of_file(expected: &str, installed: &Path) -> String {
    if !installed.is_file() {
        "NOT_INSTALLED".to_string()
    } else if normalize_text(expected) == normalize_text(&read_utf8(installed).unwrap_or_default()) {
        "SYNCED".to_string()
    } else {
        "OUT_OF_SYNC".to_string()
    }
}

fn collect_dir_files(root: &Path, rel: &str, out: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let entries = fs::read_dir(&dir)
        .map_err(|e| format!("Failed to read '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("Failed to read entry in '{}': {e}", dir.display()))?;
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let next_rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if ft.is_dir() {
            collect_dir_files(root, &next_rel, out)?;
        } else if ft.is_file() {
            out.insert(next_rel, entry.path());
        }
    }
    Ok(())
}

fn files_match(a: &Path, b: &Path) -> bool {
    let (Ok(ba), Ok(bb)) = (fs::read(a), fs::read(b)) else {
        return false;
    };
    if ba == bb {
        return true;
    }
    match (std::str::from_utf8(&ba), std::str::from_utf8(&bb)) {
        (Ok(sa), Ok(sb)) => normalize_text(sa) == normalize_text(sb),
        _ => false,
    }
}

fn status_of_dir(src_dir: &Path, installed_dir: &Path) -> String {
    if !installed_dir.is_dir() || !installed_dir.join("SKILL.md").is_file() {
        return "NOT_INSTALLED".to_string();
    }
    let mut src_files = BTreeMap::new();
    let mut dst_files = BTreeMap::new();
    if collect_dir_files(src_dir, "", &mut src_files).is_err()
        || collect_dir_files(installed_dir, "", &mut dst_files).is_err()
    {
        return "OUT_OF_SYNC".to_string();
    }
    if src_files.len() != dst_files.len() {
        return "OUT_OF_SYNC".to_string();
    }
    for (rel, src_path) in &src_files {
        let Some(dst_path) = dst_files.get(rel) else {
            return "OUT_OF_SYNC".to_string();
        };
        if !files_match(src_path, dst_path) {
            return "OUT_OF_SYNC".to_string();
        }
    }
    "SYNCED".to_string()
}

pub fn list_skills(repo_root: Option<&Path>) -> Result<Vec<SkillEntry>, String> {
    let Some(root) = repo_root else {
        return Ok(Vec::new());
    };
    let names = source_skills(root)?;
    let mut entries = Vec::new();

    for (tool_id, label, install_root) in tool_targets()? {
        if let Ok(Some(content)) = render_init_skill(root, tool_id) {
            let installed = install_root.join(INIT_SKILL).join("SKILL.md");
            entries.push(SkillEntry {
                tool: tool_id.to_string(),
                tool_label: label.to_string(),
                skill_name: INIT_SKILL.to_string(),
                is_generated: true,
                repo_path: root.join("brain").join("init.md").to_string_lossy().to_string(),
                installed_path: installed.to_string_lossy().to_string(),
                status: status_of_file(&content, &installed),
                content,
            });
        }
        for name in &names {
            let src_dir = root.join("skills").join(name);
            let repo_skill = src_dir.join("SKILL.md");
            // One unreadable skill must not hide the rest of the list.
            let Ok(content) = read_utf8(&repo_skill) else {
                continue;
            };
            let installed_dir = install_root.join(name);
            let installed = installed_dir.join("SKILL.md");
            entries.push(SkillEntry {
                tool: tool_id.to_string(),
                tool_label: label.to_string(),
                skill_name: name.clone(),
                is_generated: false,
                repo_path: repo_skill.to_string_lossy().to_string(),
                installed_path: installed.to_string_lossy().to_string(),
                status: status_of_dir(&src_dir, &installed_dir),
                content,
            });
        }
    }
    entries.sort_by(|a, b| a.tool.cmp(&b.tool).then_with(|| a.skill_name.cmp(&b.skill_name)));
    Ok(entries)
}

/// Saves the single source of a skill and reinstalls it for every tool.
pub fn save_skill(repo_root: &Path, tool: &str, skill_name: &str, content: &str) -> Result<SkillEntry, String> {
    let label = tool_label(tool).ok_or_else(|| format!("Unsupported tool '{tool}'."))?;
    if skill_name.eq_ignore_ascii_case(INIT_SKILL) {
        return Err("gloria-init-brain is generated from brain/init.md. Edit brain/init.md instead.".to_string());
    }
    if !is_safe_file_name(skill_name) || skill_name.ends_with('.') {
        return Err(format!("Invalid skill name '{skill_name}'."));
    }
    let src_dir = repo_root.join("skills").join(skill_name);
    let skill_path = src_dir.join("SKILL.md");
    if !skill_path.is_file() {
        return Err(format!("Skill file '{}' does not exist.", skill_path.display()));
    }
    let normalized = content
        .strip_prefix('\u{FEFF}')
        .unwrap_or(content)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    write_utf8_no_bom(&skill_path, &normalized)?;

    let mut installed_dir = PathBuf::new();
    for (t, _, root) in tool_targets()? {
        if root.is_dir() || root.parent().is_some_and(Path::is_dir) {
            install_one(repo_root, t, &root, skill_name)?;
        }
        if t.eq_ignore_ascii_case(tool) {
            installed_dir = root.join(skill_name);
        }
    }
    let installed_path = installed_dir.join("SKILL.md");

    Ok(SkillEntry {
        tool: tool.to_ascii_lowercase(),
        tool_label: label.to_string(),
        skill_name: skill_name.to_string(),
        is_generated: false,
        repo_path: skill_path.to_string_lossy().to_string(),
        status: status_of_dir(&src_dir, &installed_dir),
        installed_path: installed_path.to_string_lossy().to_string(),
        content: normalized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_init_skill_includes_brain_cmd_and_tool_headers() {
        let repo_root = Path::new("..");
        if !repo_root.join("brain").join("init.md").is_file() {
            return;
        }
        let claude = render_init_skill(repo_root, "claude-code").unwrap().unwrap();
        assert!(claude.contains("disable-model-invocation: true"));
        assert!(claude.contains(r#"%USERPROFILE%\.brain\brain.cmd"#));
        assert!(claude.contains("## Non-Negotiable Rules"));

        let codex = render_init_skill(repo_root, "codex").unwrap().unwrap();
        assert!(!codex.contains("disable-model-invocation"));
        assert!(codex.contains(r#"%USERPROFILE%\.brain\brain.cmd"#));
    }

    #[test]
    fn render_init_skill_handles_trailing_spaces_and_cr_line_endings() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("brain_skill_test_{nanos}"));
        fs::create_dir_all(root.join("brain")).unwrap();
        write_utf8_no_bom(
            &root.join("brain").join("init.md"),
            "\u{FEFF}intro\r## Non-Negotiable Rules   \r- Rule A\r",
        )
        .unwrap();

        let rendered = render_init_skill(&root, "CLAUDE-CODE").unwrap().unwrap();
        assert!(rendered.contains("disable-model-invocation: true"));
        assert!(rendered.contains("## Non-Negotiable Rules   \n- Rule A\n"));
        let _ = fs::remove_dir_all(&root);
    }
}
