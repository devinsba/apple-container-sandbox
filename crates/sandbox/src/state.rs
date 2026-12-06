//! One directory per sandbox under <root>/<name>/ (see `root`): state.json, events.log, repos/, ca/.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Clone)]
pub struct State {
    pub name: String,
    pub pid: u32,
    pub image: String,
    pub proxy: String,
    pub started: u64,
    /// Guest IP and published guest ports, filled in once the VM is up (used by the gateway).
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub ports: Vec<u16>,
}

/// ~/Library/Application Support/sandbox (macOS convention; XDG variables are ignored).
pub fn root() -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").context("HOME not set")?);
    let root = home.join("Library/Application Support/sandbox");
    // Earlier versions used these locations; move the first one found over, once.
    for old in [home.join(".sandbox"), home.join(".local/share/sandbox")] {
        if !root.exists() && old.is_dir() {
            fs::create_dir_all(root.parent().context("no parent")?)?;
            let _ = fs::rename(&old, &root);
        }
    }
    Ok(root)
}

pub fn dir(name: &str) -> Result<PathBuf> {
    Ok(root()?.join(name))
}

pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only probes for existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

pub fn write(s: &State) -> Result<()> {
    fs::create_dir_all(dir(&s.name)?)?;
    Ok(fs::write(dir(&s.name)?.join("state.json"), serde_json::to_vec(s)?)?)
}

pub fn remove(name: &str) {
    if let Ok(d) = dir(name) {
        let _ = fs::remove_file(d.join("state.json"));
    }
}

/// Live sandboxes; stale state files (dead pid) are ignored.
pub fn list() -> Vec<State> {
    let Ok(rd) = fs::read_dir(root().unwrap_or_default()) else { return vec![] };
    let mut v: Vec<State> = rd
        .flatten()
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path().join("state.json")).ok()?).ok())
        .filter(|s: &State| alive(s.pid))
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn stop(name: &str) -> Result<()> {
    let s = list().into_iter().find(|s| s.name == name).context("no such running sandbox")?;
    // SAFETY: plain SIGTERM; `sandbox run` handles it and tears the VM down.
    unsafe { libc::kill(s.pid as i32, libc::SIGTERM) };
    Ok(())
}

pub fn log_tail(name: &str, n: usize) -> Vec<String> {
    let text = dir(name).and_then(|d| Ok(fs::read_to_string(d.join("events.log"))?)).unwrap_or_default();
    let lines: Vec<_> = text.lines().map(str::to_owned).collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}
