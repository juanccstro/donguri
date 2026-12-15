//! What Donguri and its tiny helper `donguri-aviso` share: where each coding
//! agent keeps its hooks, how ours are added and removed, and how an agent's
//! event becomes one of ours. Only plain std + serde_json, so the helper
//! (started by the agents on every event) stays small and quick.
//!
//! Formats checked against the official docs on 2026-12-15:
//! code.claude.com/docs/en/hooks · learn.chatgpt.com/docs/hooks ·
//! docs.grok.com/build/agents-window/hooks (where cursor.com's docs point).

#![allow(dead_code)] // each of the two programs uses its own part

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const AGENTS: [&str; 3] = ["claude", "codex", "cursor"];
/// Marks our entries in the agents' files: the helper's file name.
pub const HELPER: &str = "donguri-aviso";

/// All that travels from the helper to the app. Never what was asked or done.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    pub agent: String,
    pub session: String,
    /// "prompt" | "ask" | "remind" | "tool" | "done" | "failed" | "end"
    pub kind: String,
    /// Fingerprint of the tool call, to pair a permission with its result.
    #[serde(default)]
    pub call: u64,
    /// The helper's parent processes, nearest first: one owns the window.
    #[serde(default)]
    pub parents: Vec<u32>,
}

/// The pipe the app listens on. One per Windows user and per app identity.
pub fn pipe_name(identifier: &str) -> String {
    let user: String =
        std::env::var("USERNAME").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    format!(r"\\.\pipe\{identifier}-avisos-{user}")
}

/// What the uninstaller disconnected. Installing a new version by hand
/// uninstalls the old one first: the app reads this and connects them again.
pub fn removed_note(identifier: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{identifier}-avisos.txt"))
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// The same for a permission request and for that tool's result.
fn fingerprint(v: &Value) -> u64 {
    let tool = v["tool_name"].as_str().unwrap_or_default();
    // Your answers are added to these two before they "run".
    if matches!(tool, "AskUserQuestion" | "ExitPlanMode") {
        return fnv(tool);
    }
    let mut input = v["tool_input"].clone();
    if let Some(o) = input.as_object_mut() {
        o.remove("description"); // Codex only sends it with the request
    }
    input.sort_all_objects();
    fnv(&format!("{tool}{input}"))
}

/// Turns an agent's hook input into our event (None: nothing to tell).
/// `entry` is how Claude Code was started (CLAUDE_CODE_ENTRYPOINT).
pub fn translate(agent: &str, v: &Value, entry: &str) -> Option<Event> {
    // Cursor can also run Claude Code's hooks: its own already tell us.
    // Scripts driving Claude Code (`claude -p`, SDKs) have nobody to tell.
    if agent == "claude" && (v.get("cursor_version").is_some() || entry.starts_with("sdk")) {
        return None;
    }
    let kind = match v["hook_event_name"].as_str()? {
        "UserPromptSubmit" | "beforeSubmitPrompt" => "prompt",
        "PermissionRequest" => "ask",
        "Notification" => match v["notification_type"].as_str()? {
            "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" => "remind",
            _ => return None,
        },
        "PostToolUse" | "PostToolUseFailure" => "tool",
        "Stop" => "done",
        "stop" => match v["status"].as_str() {
            Some("error") => "failed",
            Some("aborted") => "end",
            _ => "done",
        },
        "StopFailure" => "failed",
        "Interrupt" | "SessionEnd" | "sessionEnd" => "end",
        _ => return None,
    };
    let session = v["session_id"].as_str().or_else(|| v["conversation_id"].as_str())?;
    Some(Event {
        agent: agent.into(),
        session: session.chars().take(100).collect(),
        kind: kind.into(),
        call: if matches!(kind, "ask" | "tool") { fingerprint(v) } else { 0 },
        parents: Vec::new(),
    })
}

/// What the agent expects back when we have no opinion.
pub fn neutral_reply(agent: &str, v: &Value) -> &'static str {
    match (agent, v["hook_event_name"].as_str()) {
        ("cursor", Some("beforeSubmitPrompt")) => r#"{"continue":true}"#,
        ("cursor", _) => "{}",
        _ => "",
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// The agent's own folder (it exists once the agent has been used).
pub fn agent_dir(agent: &str) -> Option<PathBuf> {
    let (var, dir) = match agent {
        "claude" => (Some("CLAUDE_CONFIG_DIR"), ".claude"),
        "codex" => (Some("CODEX_HOME"), ".codex"),
        "cursor" => (None, ".cursor"),
        _ => return None,
    };
    var.and_then(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(dir)))
}

pub fn hooks_file(agent: &str) -> Option<PathBuf> {
    agent_dir(agent).map(|d| d.join(if agent == "claude" { "settings.json" } else { "hooks.json" }))
}

/// Whether a hook starts our helper.
fn ours(v: &Value) -> bool {
    v["command"].as_str().is_some_and(|c| c.contains(HELPER))
}

/// Codex and Cursor run hooks through PowerShell on Windows: a bare path
/// works in any shell, one with spaces needs `& "…"` there.
fn command_line(exe: &str, agent: &str, identifier: &str) -> String {
    let exe = match exe.contains([' ', '&', '(', ')', '\'']) {
        true if cfg!(windows) => format!("& \"{exe}\""),
        true => format!("\"{exe}\""),
        false => exe.to_string(),
    };
    format!("{exe} {agent} {identifier}")
}

/// Our hooks for one agent: event name → its entry.
/// `interrupt`: this Claude Code knows the Interrupt event (2.1.335+; older
/// ones show a warning at every start when they find an unknown event).
fn entries(agent: &str, exe: &str, identifier: &str, interrupt: bool) -> Vec<(&'static str, Value)> {
    let line = command_line(exe, agent, identifier);
    match agent {
        "claude" => {
            let group = |background: bool| {
                let mut h = json!({ "type": "command", "command": exe, "args": [agent, identifier], "timeout": 5 });
                if background {
                    h["async"] = json!(true);
                }
                json!({ "hooks": [h] })
            };
            let mut list = vec![
                ("UserPromptSubmit", group(false)),
                ("PermissionRequest", group(false)),
                ("Notification", group(false)),
                ("PostToolUse", group(true)),
                ("PostToolUseFailure", group(true)),
                ("Stop", group(false)),
                ("StopFailure", group(false)),
                ("SessionEnd", group(false)),
            ];
            if interrupt {
                list.push(("Interrupt", group(false)));
            }
            list
        }
        "codex" => ["UserPromptSubmit", "PermissionRequest", "PostToolUse", "Stop", "Interrupt", "SessionEnd"]
            .into_iter()
            .map(|e| {
                // These two may take 3 s at most.
                let timeout = if matches!(e, "Interrupt" | "SessionEnd") { 3 } else { 5 };
                (e, json!({ "hooks": [{ "type": "command", "command": line, "timeout": timeout }] }))
            })
            .collect(),
        _ => ["beforeSubmitPrompt", "stop", "sessionEnd"]
            .into_iter()
            .map(|e| (e, json!({ "command": line, "timeout": 5 })))
            .collect(),
    }
}

/// Takes our hooks out, leaving everything else as it was.
fn strip(config: &mut Value) -> bool {
    let Some(hooks) = config.get_mut("hooks").and_then(Value::as_object_mut) else { return false };
    let mut changed = false;
    hooks.retain(|_, groups| {
        let Some(list) = groups.as_array_mut() else { return true };
        let mut here = false;
        list.retain_mut(|g| {
            if ours(g) {
                here = true;
                return false;
            }
            let Some(inner) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let n = inner.len();
            inner.retain(|h| !ours(h));
            here |= inner.len() != n;
            inner.len() == n || !inner.is_empty()
        });
        changed |= here;
        !(here && list.is_empty())
    });
    let empty = hooks.is_empty();
    if changed && empty
        && let Some(root) = config.as_object_mut()
    {
        root.shift_remove("hooks"); // the rest keeps its order
    }
    changed
}

fn add(config: &mut Value, agent: &str, exe: &str, identifier: &str, interrupt: bool) -> Result<(), String> {
    strip(config);
    let root = config.as_object_mut().ok_or("la configuración no es un objeto JSON")?;
    if agent == "cursor" {
        root.entry("version").or_insert(json!(1));
    }
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks.as_object_mut().ok_or("«hooks» no es un objeto JSON")?;
    for (event, entry) in entries(agent, exe, identifier, interrupt) {
        let list = hooks.entry(event).or_insert_with(|| json!([]));
        list.as_array_mut().ok_or(format!("«hooks.{event}» no es una lista"))?.push(entry);
    }
    Ok(())
}

fn read(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(s) if !s.trim().is_empty() => {
            serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|e| format!("{}: {e}", path.display()))
        }
        Ok(_) => Ok(json!({})),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes through a temporary file, so the agent never reads half of it.
fn write(path: &Path, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())? + "\n";
    // Follow a link (dotfiles kept elsewhere) instead of replacing it.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".donguri-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// One copy of the file as it was before Donguri first touched it.
fn backup(path: &Path) -> Result<(), String> {
    let mut copy = path.as_os_str().to_owned();
    copy.push(".donguri.bak");
    let copy = PathBuf::from(copy);
    if path.exists() && !copy.exists() {
        std::fs::copy(path, copy).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn connected(agent: &str) -> bool {
    hooks_file(agent).and_then(|p| read(&p).ok()).is_some_and(|mut v| strip(&mut v))
}

pub fn connect(agent: &str, exe: &Path, identifier: &str, interrupt: bool) -> Result<(), String> {
    let path = hooks_file(agent).ok_or("agente desconocido")?;
    let mut v = read(&path)?;
    add(&mut v, agent, &exe.to_string_lossy(), identifier, interrupt)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    backup(&path)?;
    write(&path, &v)
}

pub fn disconnect(agent: &str) -> Result<(), String> {
    let path = hooks_file(agent).ok_or("agente desconocido")?;
    let mut v = read(&path)?;
    if strip(&mut v) {
        write(&path, &v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_come_and_go_without_touching_the_rest() {
        let mine = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "mi-script" }] });
        let original = json!({ "model": "x", "hooks": { "Stop": [mine], "PreToolUse": [] } });
        for agent in AGENTS {
            let mut v = original.clone();
            for _ in 0..2 {
                add(&mut v, agent, r"C:\a\donguri-aviso.exe", "com.donguri.app", true).unwrap();
            }
            let count = v.to_string().matches("donguri-aviso").count();
            assert_eq!(count, entries(agent, "", "", true).len(), "{agent}: added once");
            assert!(strip(&mut v));
            v.as_object_mut().unwrap().remove("version");
            assert_eq!(v, original, "{agent}");
            assert!(!strip(&mut v));
        }
        let mut empty = json!({});
        add(&mut empty, "claude", "donguri-aviso", "x", false).unwrap();
        assert!(empty["hooks"].get("Interrupt").is_none());
        strip(&mut empty);
        assert_eq!(empty, json!({}));
    }

    #[test]
    fn events_are_translated() {
        let t = |agent: &str, v: Value| translate(agent, &v, "claude-desktop").map(|e| e.kind);
        let ev = |name: &str| json!({ "session_id": "s", "hook_event_name": name });
        assert_eq!(t("claude", ev("UserPromptSubmit")).as_deref(), Some("prompt"));
        assert_eq!(t("codex", ev("Stop")).as_deref(), Some("done"));
        assert_eq!(t("claude", ev("PreToolUse")), None);
        assert_eq!(translate("claude", &ev("Stop"), "sdk-cli"), None);
        let idle = json!({ "session_id": "s", "hook_event_name": "Notification", "notification_type": "idle_prompt" });
        assert_eq!(t("claude", idle), None);
        let cursor =
            json!({ "conversation_id": "c", "hook_event_name": "stop", "status": "aborted", "cursor_version": "3" });
        assert_eq!(t("cursor", cursor.clone()).as_deref(), Some("end"));
        assert_eq!(t("claude", cursor), None);
    }

    #[test]
    fn a_result_matches_its_permission() {
        let f = |name: &str, tool: &str, input: Value| {
            let v = json!({ "session_id": "s", "hook_event_name": name, "tool_name": tool, "tool_input": input });
            translate("codex", &v, "").unwrap().call
        };
        let asked = f("PermissionRequest", "Bash", json!({ "command": "ls", "description": "why" }));
        assert_eq!(asked, f("PostToolUse", "Bash", json!({ "command": "ls" })));
        assert_ne!(asked, f("PostToolUse", "Bash", json!({ "command": "pwd" })));
        assert_eq!(
            f("PermissionRequest", "AskUserQuestion", json!({ "questions": [] })),
            f("PostToolUse", "AskUserQuestion", json!({ "questions": [], "answers": {} }))
        );
    }

    #[test]
    fn paths_with_spaces_are_quoted() {
        assert_eq!(command_line("C:\\a\\d.exe", "codex", "id"), "C:\\a\\d.exe codex id");
        assert!(command_line("C:\\a b\\d.exe", "codex", "id").ends_with("\"C:\\a b\\d.exe\" codex id"));
    }
}
