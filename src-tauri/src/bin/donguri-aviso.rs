//! Started by Claude Code, Codex or Cursor on their events (Ajustes →
//! Integraciones): tells Donguri "working", "needs you" or "done" and quits.
//! It never decides anything for the agent, never waits for Donguri, and
//! passes on only the event's name and an id, not what was asked or done.
//!
//! `donguri-aviso <agent> <app identifier>` · `donguri-aviso --quitar <app
//! identifier>` removes the hooks from every agent (the uninstaller runs it).

#[path = "../agent_hooks.rs"]
mod agent_hooks;

use std::io::{Read, Write};

fn main() {
    let mut args = std::env::args().skip(1);
    let agent = args.next().unwrap_or_default();
    if agent == "--quitar" {
        let was: Vec<&str> = agent_hooks::AGENTS.into_iter().filter(|a| agent_hooks::connected(a)).collect();
        for agent in &was {
            let _ = agent_hooks::disconnect(agent);
        }
        if let (Some(identifier), false) = (args.next(), was.is_empty()) {
            let _ = std::fs::write(agent_hooks::removed_note(&identifier), was.join("\n"));
        }
        return;
    }
    let (true, Some(identifier)) = (agent_hooks::AGENTS.contains(&agent.as_str()), args.next()) else { return };

    let mut raw = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw);
    let Ok(input) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { return };
    let mut out = std::io::stdout();
    let _ = out.write_all(agent_hooks::neutral_reply(&agent, &input).as_bytes());
    let _ = out.flush();

    let entry = std::env::var("CLAUDE_CODE_ENTRYPOINT").unwrap_or_default();
    let Some(mut event) = agent_hooks::translate(&agent, &input, &entry) else { return };
    if matches!(event.kind.as_str(), "prompt" | "ask" | "remind") {
        event.parents = parents();
    }
    if let Ok(line) = serde_json::to_vec(&event) {
        send(&agent_hooks::pipe_name(&identifier), &line);
    }
}

/// If Donguri is not running there is no pipe: done at once.
fn send(pipe: &str, line: &[u8]) {
    const PIPE_BUSY: i32 = 231;
    for _ in 0..15 {
        match std::fs::OpenOptions::new().write(true).open(pipe) {
            Ok(mut f) => {
                let _ = f.write_all(line);
                return;
            }
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => return,
        }
    }
}

/// Process ids from our parent up, to find the window the agent lives in.
#[cfg(windows)]
fn parents() -> Vec<u32> {
    use std::collections::HashMap;
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        },
    };
    let mut parent_of = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        while more {
            parent_of.insert(p.th32ProcessID, p.th32ParentProcessID);
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    let mut chain = Vec::new();
    let mut pid = std::process::id();
    while let Some(&up) = parent_of.get(&pid) {
        if up == 0 || chain.contains(&up) || chain.len() >= 16 {
            break;
        }
        chain.push(up);
        pid = up;
    }
    if let Some(terminal) = terminal(&chain) {
        chain.insert(0, terminal);
    }
    chain
}

/// Windows Terminal shows shells it did not start, so it may not be among the
/// parents: ask the console they run in which window it belongs to.
#[cfg(windows)]
fn terminal(parents: &[u32]) -> Option<u32> {
    use windows::Win32::{
        System::Console::{AttachConsole, FreeConsole, GetConsoleWindow},
        UI::WindowsAndMessaging::{GetAncestor, GetWindowThreadProcessId, IsWindowVisible, GA_ROOTOWNER},
    };
    parents.iter().take(6).find_map(|&pid| unsafe {
        let _ = FreeConsole(); // ours: agents start us in a hidden one
        AttachConsole(pid).ok()?;
        let window = GetAncestor(GetConsoleWindow(), GA_ROOTOWNER);
        let mut owner = 0;
        if IsWindowVisible(window).as_bool() {
            GetWindowThreadProcessId(window, Some(&mut owner));
        }
        let _ = FreeConsole();
        (owner != 0).then_some(owner)
    })
}

#[cfg(not(windows))]
fn parents() -> Vec<u32> {
    Vec::new()
}
