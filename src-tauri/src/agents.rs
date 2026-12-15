//! What your coding agents (Claude Code, Codex, Cursor) are up to, told by
//! `donguri-aviso` over a local pipe: the squirrel types while any of them
//! works, cheers when one finishes and insists while one waits for you, until
//! you answer it, go to its window or click her. Nothing polls, no network.

use crate::{
    agent_hooks::{self, Event},
    i18n::t,
    notices, popups, presence,
};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};
use tauri::{AppHandle, Emitter, Manager};

/// A turn this long without a word was cut off (closed terminal, crash).
const WORK_STALE: i64 = 45 * 60;
const ASK_STALE: i64 = 8 * 3600;

/// The window showing an agent: its process and lower-cased executable.
type Host = (u32, String);

struct Ask {
    call: u64,
    /// You already went to its window (or clicked her): no need to insist.
    seen: bool,
}

struct Session {
    agent: String,
    id: String,
    last: i64,
    ask: Option<Ask>,
    host: Option<Host>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Effect {
    None,
    Asks,
    Done,
    Failed,
}

#[derive(Default)]
pub struct Agents {
    sessions: Vec<Session>,
    sweeping: bool,
    /// Process showing the agent that finished last.
    finished: Option<u32>,
    /// She is insisting right now (and came out of hiding for it).
    insisting: bool,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Status {
    /// "idle" | "work" | "ask"
    state: &'static str,
    working: Vec<&'static str>,
    asking: Vec<&'static str>,
}

fn name(agent: &str) -> &'static str {
    match agent {
        "claude" => "Claude Code",
        "codex" => "Codex",
        _ => "Cursor",
    }
}

impl Agents {
    fn position(&self, e: &Event) -> Option<usize> {
        self.sessions.iter().position(|s| s.agent == e.agent && s.id == e.session)
    }

    fn apply(&mut self, e: &Event, host: Option<Host>, now: i64) -> Effect {
        let at = self.position(e);
        match e.kind.as_str() {
            "done" | "failed" | "end" => {
                if let Some(i) = at {
                    self.sessions.remove(i);
                }
                return match e.kind.as_str() {
                    "done" => Effect::Done,
                    "failed" => Effect::Failed,
                    _ => Effect::None,
                };
            }
            // Only its own result answers a question: others may run beside
            // it. It never starts a session: it may arrive after the turn.
            "tool" => {
                if let Some(i) = at {
                    let s = &mut self.sessions[i];
                    s.last = now;
                    if s.ask.as_ref().is_some_and(|a| a.call == e.call || a.call == 0) {
                        s.ask = None;
                    }
                }
                return Effect::None;
            }
            "prompt" | "ask" | "remind" => {}
            _ => return Effect::None,
        }
        let i = at.unwrap_or_else(|| {
            let (agent, id) = (e.agent.clone(), e.session.clone());
            self.sessions.push(Session { agent, id, last: now, ask: None, host: None });
            self.sessions.len() - 1
        });
        let s = &mut self.sessions[i];
        s.last = now;
        if host.is_some() {
            s.host = host;
        }
        let call = match (e.kind.as_str(), &s.ask) {
            ("prompt", _) => {
                s.ask = None;
                return Effect::None;
            }
            ("ask", _) => e.call,
            // A reminder comes some seconds later if it is still waiting:
            // insist again if you looked but did not answer (and some
            // questions only send this).
            (_, Some(a)) if !a.seen => return Effect::None,
            (_, Some(a)) => a.call,
            (_, None) => 0,
        };
        s.ask = Some(Ask { call, seen: false });
        Effect::Asks
    }

    /// Drops what went quiet for too long; seconds until the next check.
    fn sweep(&mut self, now: i64) -> Option<i64> {
        let limit = |s: &Session| s.last + if s.ask.is_some() { ASK_STALE } else { WORK_STALE };
        self.sessions.retain(|s| limit(s) > now);
        self.sessions.iter().map(|s| limit(s) - now).min()
    }

    /// You are at that app now (None: everywhere). True if it was insisting.
    fn seen(&mut self, exe: Option<&str>) -> bool {
        let mut any = false;
        for s in &mut self.sessions {
            let here = exe.is_none_or(|x| s.host.as_ref().is_some_and(|(_, h)| h == x));
            if here && let Some(a) = s.ask.as_mut().filter(|a| !a.seen) {
                a.seen = true;
                any = true;
            }
        }
        any
    }

    fn status(&self) -> Status {
        let (mut working, mut asking) = (Vec::new(), Vec::new());
        for s in &self.sessions {
            let list = if s.ask.is_some() { &mut asking } else { &mut working };
            if !list.contains(&name(&s.agent)) {
                list.push(name(&s.agent));
            }
        }
        let insist = self.sessions.iter().any(|s| s.ask.as_ref().is_some_and(|a| !a.seen));
        let state = if insist {
            "ask"
        } else if self.sessions.is_empty() {
            "idle"
        } else {
            "work"
        };
        Status { state, working, asking }
    }
}

fn agents(app: &AppHandle) -> MutexGuard<'_, Agents> {
    app.state::<Mutex<Agents>>().inner().lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn init(app: &AppHandle) {
    app.manage(Mutex::new(Agents::default()));
    #[cfg(windows)]
    listen(app.clone());
    let handle = app.clone();
    std::thread::spawn(move || reconnect(&handle));
}

/// Just updated by hand (the old version was uninstalled a moment ago): put
/// back the connections the user had.
fn reconnect(app: &AppHandle) {
    let note = agent_hooks::removed_note(&app.config().identifier);
    let Ok(list) = std::fs::read_to_string(&note) else { return };
    let age = std::fs::metadata(&note).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    let _ = std::fs::remove_file(&note);
    if age.is_none_or(|a| a.as_secs() < 3600) {
        for agent in list.lines() {
            let _ = link(app, agent, true);
        }
    }
}

fn link(app: &AppHandle, agent: &str, connect: bool) -> Result<(), String> {
    if !connect {
        return agent_hooks::disconnect(agent);
    }
    let exe = helper().ok_or("No encuentro donguri-aviso junto a la app")?;
    let interrupt = agent == "claude" && crate::integrations::claude_code_knows_interrupt();
    agent_hooks::connect(agent, &exe, &app.config().identifier, interrupt)
}

/// Waits (asleep) for the helper's messages: one short JSON per connection.
#[cfg(windows)]
fn listen(app: AppHandle) {
    use std::time::Duration;
    use tokio::{io::AsyncReadExt, net::windows::named_pipe::ServerOptions};
    tauri::async_runtime::spawn(async move {
        let pipe = agent_hooks::pipe_name(&app.config().identifier);
        let make = |first: bool| ServerOptions::new().first_pipe_instance(first).access_outbound(false).create(&pipe);
        let Ok(mut server) = make(true) else { return };
        loop {
            if server.connect().await.is_err() {
                // A client that came and went; start over with a fresh one.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let Ok(next) = make(false) else { return };
                server = next;
                continue;
            }
            // The next one has to exist before this one is served.
            let Ok(next) = make(false) else { return };
            let mut client = std::mem::replace(&mut server, next).take(8192);
            let mut buf = Vec::new();
            // One at a time, so an answer never overtakes its question.
            let _ = tokio::time::timeout(Duration::from_secs(1), client.read_to_end(&mut buf)).await;
            let Ok(event) = serde_json::from_slice::<Event>(&buf) else { continue };
            if agent_hooks::AGENTS.contains(&event.agent.as_str()) {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || on_event(&handle, &event));
            }
        }
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
fn on_event(app: &AppHandle, e: &Event) {
    let host = crate::platform::window_owner(&e.parents);
    #[cfg(debug_assertions)]
    eprintln!("[agents] {} {} call={:x} host={host:?}", e.agent, e.kind, e.call);
    let (effect, shown_in) = {
        let mut a = agents(app);
        // Before the event: it may end the session.
        let known = a.position(e).and_then(|i| a.sessions[i].host.clone());
        let shown = host.clone().or(known);
        let effect = a.apply(e, host, now());
        if matches!(effect, Effect::Done | Effect::Failed) {
            a.finished = shown.as_ref().map(|(pid, _)| *pid);
        }
        (effect, shown.map(|(_, exe)| exe))
    };
    refresh(app);
    sweep_later(app);

    let (anim, kind, text) = match effect {
        Effect::None => return,
        Effect::Asks => ("alert", "agent-ask", "agent_asks"),
        Effect::Done => ("agent-done", "agent-done", "agent_done"),
        Effect::Failed => ("error", "agent-failed", "agent_failed"),
    };
    presence::animate(app, anim);
    let (en, hidden, front) = {
        let st = presence::state(app);
        (st.settings.en(), st.hidden(), st.foreground_exe.clone())
    };
    // In full screen or hidden on purpose, not a word: she insists when she is
    // back. And no "done" bubble for whoever is already looking at it.
    let watching = shown_in.is_some() && shown_in == front;
    if !hidden && (effect == Effect::Asks || !watching) {
        notices::show(app, kind, &t(en, text).replace("{a}", name(&e.agent)));
    }
}

/// Tells the squirrel, and keeps her out of hiding while somebody asks.
fn refresh(app: &AppHandle) {
    let (status, insist, before) = {
        let mut a = agents(app);
        let status = a.status();
        let insist = status.state == "ask";
        let before = std::mem::replace(&mut a.insisting, insist);
        (status, insist, before)
    };
    let _ = app.emit_to(presence::SQUIRREL, "agents", status);
    if insist && !before {
        presence::show_for_action(app);
    } else if before && !insist {
        notices::close_if(app, "agent-ask");
        if !popups::any_open(app) {
            presence::release_peek(app);
        }
    }
}

/// One sleeping thread at most, and only while there is a session to outlive.
fn sweep_later(app: &AppHandle) {
    let wait = {
        let mut a = agents(app);
        if a.sweeping {
            return;
        }
        let Some(wait) = a.sweep(now()) else { return };
        a.sweeping = true;
        wait
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(wait.max(1) as u64 + 1));
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            {
                let mut a = agents(&handle);
                a.sweeping = false;
                a.sweep(now());
            }
            refresh(&handle);
            sweep_later(&handle);
        });
    });
}

/// That app came to the front or was clicked: you are on it.
pub fn on_visit(app: &AppHandle, exe: &str) {
    if agents(app).seen(Some(exe)) {
        refresh(app);
    }
}

/// Whether she is insisting (cheap: asked on every click).
pub fn insisting(app: &AppHandle) -> bool {
    agents(app).insisting
}

// ------------------------------------------------------------------ commands

#[tauri::command]
pub fn agents_status(app: AppHandle) -> Status {
    agents(&app).status()
}

/// Clicked her (or the bubble): she calms down and takes you to the agent.
#[tauri::command]
pub fn agents_attend(app: AppHandle) {
    let pid = {
        let mut a = agents(&app);
        let asking = a.sessions.iter().filter(|s| s.ask.as_ref().is_some_and(|k| !k.seen));
        let pid = asking.filter_map(|s| s.host.as_ref().map(|(pid, _)| *pid)).next_back();
        a.seen(None);
        pid.or(a.finished.take())
    };
    refresh(&app);
    if let Some(pid) = pid {
        crate::platform::focus_process(pid);
    }
}

#[derive(Serialize)]
pub struct Link {
    id: &'static str,
    name: &'static str,
    /// Used on this computer (its folder exists).
    found: bool,
    connected: bool,
    path: Option<String>,
}

fn helper() -> Option<PathBuf> {
    let file = format!("{}{}", agent_hooks::HELPER, std::env::consts::EXE_SUFFIX);
    let path = std::env::current_exe().ok()?.parent()?.join(file);
    path.exists().then_some(path)
}

#[tauri::command]
pub fn agent_links() -> Vec<Link> {
    agent_hooks::AGENTS
        .into_iter()
        .map(|id| Link {
            id,
            name: name(id),
            found: agent_hooks::agent_dir(id).is_some_and(|d| d.is_dir()),
            connected: agent_hooks::connected(id),
            path: agent_hooks::hooks_file(id).map(|p| p.to_string_lossy().into()),
        })
        .collect()
}

/// Off the main thread: finding Claude Code's version may start it.
#[tauri::command(async)]
pub fn agent_link(app: AppHandle, agent: String, connect: bool) -> Result<Vec<Link>, String> {
    link(&app, &agent, connect)?;
    if !connect {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            agents(&handle).sessions.retain(|s| s.agent != agent);
            refresh(&handle);
        });
    }
    Ok(agent_links())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(session: &str, kind: &str, call: u64) -> Event {
        Event { agent: "claude".into(), session: session.into(), kind: kind.into(), call, parents: vec![] }
    }

    #[test]
    fn a_turn_with_a_question() {
        let mut a = Agents::default();
        a.apply(&ev("1", "prompt", 0), None, 0);
        assert_eq!(a.status().state, "work");
        assert_eq!(a.apply(&ev("1", "ask", 7), None, 1), Effect::Asks);
        a.apply(&ev("1", "tool", 9), None, 2); // another tool, running beside it
        assert_eq!(a.status().state, "ask");
        a.apply(&ev("1", "tool", 7), None, 3);
        assert_eq!(a.status().state, "work");
        assert_eq!(a.apply(&ev("1", "done", 0), None, 4), Effect::Done);
        a.apply(&ev("1", "tool", 7), None, 5); // late: must not revive it
        assert_eq!(a.status().state, "idle");
    }

    #[test]
    fn going_to_its_window_calms_her_and_a_reminder_wakes_her() {
        let mut a = Agents::default();
        a.apply(&ev("1", "ask", 7), Some((1, "claude.exe".into())), 0);
        assert_eq!(a.apply(&ev("1", "remind", 0), None, 1), Effect::None);
        assert!(!a.seen(Some("brave.exe")));
        assert!(a.seen(Some("claude.exe")));
        assert_eq!(a.status().state, "work");
        assert_eq!(a.status().asking, ["Claude Code"]);
        assert_eq!(a.apply(&ev("1", "remind", 0), None, 6), Effect::Asks);
        assert_eq!(a.status().state, "ask");
        assert!(a.seen(None));
        a.apply(&ev("1", "tool", 7), None, 9);
        assert!(a.status().asking.is_empty());
    }

    #[test]
    fn several_at_once_and_forgotten_ones() {
        let mut a = Agents::default();
        a.apply(&ev("1", "prompt", 0), None, 0);
        a.apply(&ev("2", "ask", 1), None, 0);
        assert_eq!(a.status().state, "ask");
        a.apply(&ev("2", "end", 0), None, 1);
        assert_eq!(a.status().state, "work");
        assert_eq!(a.sweep(10), Some(WORK_STALE - 10));
        assert_eq!(a.sweep(WORK_STALE), None);
        assert_eq!(a.status().state, "idle");
    }
}
