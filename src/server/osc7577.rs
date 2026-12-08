//! OSC 7577, Program Resume Protocol 0.6: a program reports how to resume
//! it, and the `[resume]` rules decide whether grofe ever runs that.
//!
//! Each pane's first process gets its own `OSC7577_TOKEN`; a report is
//! `pid=..:time=..:argv=..:cwd=..:mac=..` with `mac` the SHA-256 hex of the
//! body before `:mac=`, a colon and the token. A good report becomes the
//! pane's resume, bound to the reporting pid like any other resume (see
//! `resume.rs`), so a pid that exits drops it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};

use crate::config::{ConfigKind, ConfigResume, Resolved};
use crate::server::State;
use crate::server::agents::kinds;
use crate::server::resume::{self, Binding};
use crate::types::PaneId;

/// How far a report's `time` may be from the server clock, in seconds.
const SKEW: u64 = 60;
const MAX_ARGV: usize = 1024;
const KNOWN: [&str; 7] = ["pid", "time", "argv", "cwd", "clear", "need", "mac"];

/// One trust rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub name: String,
    pub command: Vec<String>,
    pub dir: Vec<String>,
}

/// The rules in force: the built-in ones, the legacy `[agents.kinds]`
/// templates, then `[resume.trust]`, each by name over the one before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rules(Vec<Rule>);

fn program(template: &str) -> Vec<String> {
    template.split(' ').take(1).map(String::from).collect()
}

impl Rules {
    pub(crate) fn new(cfg: &ConfigResume, kinds_cfg: &BTreeMap<String, ConfigKind>) -> Rules {
        let mut rules = Rules(Vec::new());
        let builtin = kinds::builtin().into_iter().map(|k| (k.name, k.resume));
        let legacy = kinds_cfg.iter().map(|(n, k)| (n.clone(), k.resume.clone()));
        for (name, template) in builtin.filter(|_| cfg.defaults).chain(legacy) {
            if let Some(t) = template {
                rules.set(name, Some(program(&t)), None);
            }
        }
        for (name, t) in &cfg.trust {
            if t.enabled == Some(false) {
                rules.0.retain(|r| &r.name != name);
            } else {
                rules.set(name.clone(), t.command.clone(), t.dir.clone());
            }
        }
        rules
    }

    /// Replaces the rule `name`, a key left `None` keeping what it had.
    fn set(&mut self, name: String, command: Option<Vec<String>>, dir: Option<Vec<String>>) {
        let at = self.0.iter().position(|r| r.name == name);
        let old = at.map(|i| self.0.remove(i));
        let rule = Rule {
            command: command
                .or_else(|| old.as_ref().map(|r| r.command.clone()))
                .unwrap_or_else(|| vec![name.clone()]),
            dir: dir.or_else(|| old.map(|r| r.dir)).unwrap_or_default(),
            name,
        };
        self.0.insert(at.unwrap_or(self.0.len()), rule);
    }

    /// The name of the rule that allows `argv` in `cwd`, else why not:
    /// `no rule` or `dir`. `home` is what `~` in a rule's `dir` means.
    pub(crate) fn check(
        &self,
        argv: &[String],
        cwd: &Path,
        home: &Path,
    ) -> Result<&str, &'static str> {
        let Some(first) = argv.first() else {
            return Err("no rule");
        };
        let cwd = &canonical(cwd);
        let base = first.rsplit('/').next().unwrap_or(first);
        let mut matched = false;
        for r in self.0.iter().filter(|r| {
            r.command
                .iter()
                .any(|c| c == first || c == base && !c.contains('/'))
        }) {
            matched = true;
            let under = |d: &String| {
                let dir = match d.strip_prefix('~') {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(d),
                };
                cwd.starts_with(canonical(&dir))
            };
            if r.dir.is_empty() || r.dir.iter().any(under) {
                return Ok(&r.name);
            }
        }
        Err(if matched { "dir" } else { "no rule" })
    }
}

/// What a report body comes to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Dropped without a trace on the records: the reason.
    Ignored(&'static str),
    /// Valid mac but broken grammar: the pid's record goes.
    Reject(i32),
    Clear(i32),
    Report {
        pid: i32,
        argv: Vec<String>,
        cwd: Option<PathBuf>,
    },
}

fn mac_of(head: &str, token: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, format!("{head}:{token}").as_bytes());
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// `path` with `..` and symlinks resolved, or as it is when it does not exist.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Equal strings, in time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn decode(b64: &str) -> Option<String> {
    String::from_utf8(STANDARD.decode(b64).ok()?).ok()
}

/// The argv and cwd of a report whose mac is good, or `None` for a grammar
/// error. `fields` are its `key=value` pairs.
fn grammar(fields: &[(&str, &str)]) -> Option<(Option<Vec<String>>, Option<PathBuf>)> {
    let get = |k: &str| fields.iter().find(|(f, _)| *f == k).map(|(_, v)| *v);
    if let Some(need) = get("need")
        && need.split(',').any(|n| !KNOWN.contains(&n))
    {
        return None;
    }
    let cwd = match get("cwd") {
        Some(c) => Some(PathBuf::from(decode(c).filter(|c| c.starts_with('/'))?)),
        None => None,
    };
    match (get("argv"), get("clear")) {
        (None, Some("1")) => Some((None, cwd)),
        (Some(a), None) => {
            let argv: Vec<String> = a.split(',').map(decode).collect::<Option<_>>()?;
            let first = argv.first()?;
            let ok = argv.len() <= MAX_ARGV
                && !first.is_empty()
                && (!first.contains('/') || first.starts_with('/'))
                && resume::plain_word(first)
                && argv.iter().all(|w| !w.contains('\0'));
            ok.then_some((Some(argv), cwd))
        }
        _ => None,
    }
}

/// Judges one report body: mac, then clock, then replay, then grammar.
pub(crate) fn judge(token: &str, body: &[u8], now: u64, seen: &mut HashSet<(i32, u64)>) -> Outcome {
    let Some((head, mac)) = std::str::from_utf8(body)
        .ok()
        .and_then(|b| b.rsplit_once(":mac="))
    else {
        return Outcome::Ignored("bad mac");
    };
    if !same(mac, &mac_of(head, token)) {
        return Outcome::Ignored("bad mac");
    }
    let fields: Vec<(&str, &str)> = head.split(':').filter_map(|f| f.split_once('=')).collect();
    let num = |k: &str| fields.iter().find(|(f, _)| *f == k).map(|(_, v)| *v);
    let (Some(pid), Some(time)) = (
        num("pid")
            .and_then(|p| p.parse::<i32>().ok())
            .filter(|p| *p > 0),
        num("time").and_then(|t| t.parse::<u64>().ok()),
    ) else {
        return Outcome::Ignored("bad grammar");
    };
    if now.abs_diff(time) > SKEW {
        return Outcome::Ignored("bad time");
    }
    seen.retain(|(_, t)| now.abs_diff(*t) <= SKEW * 2);
    if !seen.insert((pid, time)) {
        return Outcome::Ignored("replay");
    }
    if head.split(':').any(|f| !f.contains('=')) {
        return Outcome::Reject(pid);
    }
    match grammar(&fields) {
        None => Outcome::Reject(pid),
        Some((None, _)) => Outcome::Clear(pid),
        Some((Some(argv), cwd)) => Outcome::Report { pid, argv, cwd },
    }
}

/// The server's 7577 state: a token per pane, the replay window, the rules
/// and the last verdict per pane (`agent explain`).
pub struct Resume7577 {
    tokens: HashMap<PaneId, String>,
    seen: HashSet<(i32, u64)>,
    verdicts: HashMap<PaneId, String>,
    rules: Rules,
    allow_root: bool,
}

impl Default for Resume7577 {
    fn default() -> Self {
        Resume7577 {
            tokens: HashMap::new(),
            seen: HashSet::new(),
            verdicts: HashMap::new(),
            rules: Rules::new(&ConfigResume::default(), &BTreeMap::new()),
            allow_root: false,
        }
    }
}

impl Resume7577 {
    pub(crate) fn configure(&mut self, r: &Resolved) {
        self.rules = Rules::new(&r.resume, &r.agents.kinds);
        self.allow_root = r.resume.allow_root;
    }

    /// A fresh token for `pane`'s first process: 32 characters of
    /// `[A-Za-z0-9_-]` from the OS RNG. // ponytail: a token outlives its
    /// pane in this map (32 bytes each); nothing prunes it.
    pub(crate) fn new_token(&mut self, pane: PaneId) -> Option<String> {
        let mut bytes = [0u8; 24];
        // No RNG, no token: the pane's reports are ignored.
        if SystemRandom::new().fill(&mut bytes).is_err() {
            self.tokens.remove(&pane);
            return None;
        }
        let token = URL_SAFE_NO_PAD.encode(bytes);
        self.tokens.insert(pane, token.clone());
        Some(token)
    }

    pub(crate) fn verdict(&self, pane: PaneId) -> Option<&str> {
        self.verdicts.get(&pane).map(String::as_str)
    }

    pub(crate) fn rules(&self) -> &Rules {
        &self.rules
    }

    pub(crate) fn note(&mut self, pane: PaneId, verdict: String) {
        self.verdicts.insert(pane, verdict);
    }
}

/// The home of the user the server runs as.
pub(crate) fn home() -> PathBuf {
    nix::unistd::User::from_uid(nix::unistd::Uid::current())
        .ok()
        .flatten()
        .map(|u| u.dir)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_default()
}

/// `rules`' verdict on `argv` in `cwd` as the text `agent explain` shows.
pub(crate) fn verdict_text(rules: &Rules, argv: &[String], cwd: &Path) -> (Option<String>, String) {
    match rules.check(argv, cwd, &home()) {
        Ok(rule) => (Some(rule.to_string()), format!("allowed by rule {rule}")),
        Err(why) => (None, format!("refused: {why}")),
    }
}

/// An OSC 7577 body from `pane`.
pub(crate) fn on_report(state: &mut State, pane: PaneId, body: &[u8]) {
    let r = &mut state.osc7577;
    if nix::unistd::geteuid().is_root() && !r.allow_root {
        return;
    }
    let Some(token) = r.tokens.get(&pane) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match judge(token, body, now, &mut r.seen) {
        Outcome::Ignored(why) => r.note(pane, format!("report ignored: {why}")),
        Outcome::Reject(pid) => {
            r.note(pane, "refused: bad grammar".into());
            drop_record(state, pane, pid);
        }
        Outcome::Clear(pid) => {
            r.note(pane, "cleared".into());
            drop_record(state, pane, pid);
        }
        Outcome::Report { pid, argv, cwd } => {
            let Some(p) = state.model.panes.get(&pane) else {
                return;
            };
            // The reported cwd is not trusted: restore uses the pane's own directory.
            let _ = cwd;
            let cwd = p.handle.current_path().unwrap_or_else(|| p.cwd.clone());
            let (allowed, text) = verdict_text(state.osc7577.rules(), &argv, &cwd);
            state.osc7577.note(pane, text);
            match (allowed, Binding::of(pid)) {
                (Some(_), Some(binding)) => {
                    let argv = resume::resolve_for_pane(state, pane, argv);
                    resume::assign(state, pane, argv, Some(binding));
                }
                _ => drop_record(state, pane, pid),
            }
        }
    }
}

/// Removes `pane`'s resume when it is the record of `pid`.
fn drop_record(state: &mut State, pane: PaneId, pid: i32) {
    if state
        .model
        .panes
        .get(&pane)
        .and_then(|p| p.resume_binding)
        .is_some_and(|b| b.pid == pid)
    {
        resume::clear(state, pane);
    }
}

#[cfg(test)]
mod tests;
