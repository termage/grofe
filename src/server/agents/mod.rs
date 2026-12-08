//! Agent status: the per-pane store and the report rules (spec §2).

pub(crate) mod detect;
pub(crate) mod headless;
mod history;
pub(crate) mod kinds;
pub(crate) mod osc;
mod rank;
pub(crate) mod screen;
mod text;
pub(crate) mod waiters;
pub(crate) mod worktree;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::Instant;

use crate::server::resume::Binding;
use crate::types::PaneId;

pub(crate) use detect::Source;
pub(crate) use rank::{Rank, rank, rank_of};
pub(crate) use text::{sanitize, valid_kind, valid_session_id};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
}

impl AgentState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AgentState::Idle => "idle",
            AgentState::Working => "working",
            AgentState::Blocked => "blocked",
            AgentState::Done => "done",
            AgentState::Error => "error",
        }
    }
}

/// What a report asks for: set a state, or drop the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportState {
    Set(AgentState),
    Clear,
}

impl ReportState {
    pub fn parse(s: &str) -> Option<ReportState> {
        Some(match s {
            "idle" => ReportState::Set(AgentState::Idle),
            "working" => ReportState::Set(AgentState::Working),
            "blocked" => ReportState::Set(AgentState::Blocked),
            "done" | "completed" => ReportState::Set(AgentState::Done),
            "error" => ReportState::Set(AgentState::Error),
            "clear" | "exited" => ReportState::Clear,
            _ => return None,
        })
    }
}

/// What an OSC 7501 report carries besides a [`Report`]: the record it is for
/// (`id`, `a/b`; empty for the pane's root record) and its decoration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Extra {
    pub id: String,
    pub progress: Option<u8>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub state: ReportState,
    pub kind: Option<String>,
    pub msg: Option<String>,
    pub blocked: Option<String>,
    pub session_id: Option<String>,
    /// The sender's timestamp, microseconds.
    pub ts: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Agent {
    pub kind: Option<String>,
    pub state: AgentState,
    pub blocked: Option<String>,
    pub msg: Option<String>,
    pub since: Instant,
    pub unseen: bool,
    pub session_id: Option<String>,
    pub reported: bool,
    pub last_report: u64,
    pub binding: Option<Binding>,
    /// The messages reports carried, oldest first, up to `history::HISTORY_CAP`.
    pub history: VecDeque<String>,
    /// What the state last came from; `None` for a record made by a scan.
    pub source: Option<Source>,
    /// From the last OSC 7501 report of the root record.
    pub progress: Option<u8>,
    pub title: Option<String>,
    /// The records OSC 7501 reports made under the root, by `id` path.
    pub children: BTreeMap<String, Child>,
}

/// A record under a pane's root record (an OSC 7501 report with an `id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Child {
    pub state: AgentState,
    pub blocked: Option<String>,
    pub msg: Option<String>,
    pub title: Option<String>,
    pub progress: Option<u8>,
    pub since: Instant,
    pub unseen: bool,
}

impl Child {
    /// What a list shows for the record: its title, else its `id`.
    pub(crate) fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.title.as_deref().unwrap_or(id)
    }
}

/// `text` followed by the progress as `NN%`, when there is one.
pub(crate) fn with_progress(text: String, progress: Option<u8>) -> String {
    match progress {
        Some(p) => format!("{text} {p}%"),
        None => text,
    }
}

/// The most records a pane keeps, its root included.
const MAX_RECORDS: usize = 256;

fn is_running(state: AgentState) -> bool {
    matches!(state, AgentState::Working | AgentState::Blocked)
}

impl Agent {
    fn new(state: AgentState, now: Instant, binding: Option<Binding>) -> Agent {
        Agent {
            kind: None,
            state,
            blocked: None,
            msg: None,
            since: now,
            unseen: false,
            session_id: None,
            reported: false,
            last_report: 0,
            binding,
            history: VecDeque::new(),
            source: None,
            progress: None,
            title: None,
            children: BTreeMap::new(),
        }
    }
}

/// What a report changed; `new` is `None` when the record was removed.
/// `kind` is the record's kind at that moment, kept here because a removed
/// record can no longer be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub old: Option<AgentState>,
    pub new: Option<AgentState>,
    pub kind: Option<String>,
    pub session_changed: bool,
    /// The message the report itself carried (sanitised), not the stored one.
    pub msg: Option<String>,
}

#[derive(Debug, Default)]
pub struct Agents {
    map: HashMap<PaneId, Agent>,
    /// The `system` jobs running that asked to show: not agents.
    pub(crate) jobs: Vec<headless::Job>,
    /// Screen detection files by kind (see `detect::load`).
    pub(crate) detect: HashMap<String, detect::DetectFile>,
    /// `agent prompt --wait` calls still waiting.
    pub(crate) waiters: Vec<waiters::Waiter>,
    waiter_seq: u64,
    /// Screen detection's pending reads (see `agent_control::note_output`).
    pub(crate) scan: screen::Scan,
}

impl Agents {
    /// Apply a report. `None` when it was dropped or changed nothing.
    pub fn apply(&mut self, pane: PaneId, r: Report, seen: bool, now: Instant) -> Option<Change> {
        if let Some(a) = self.map.get(&pane)
            && r.ts < a.last_report
        {
            return None;
        }
        self.scan.prompted.remove(&pane);
        let state = match r.state {
            ReportState::Clear => {
                let a = self.map.remove(&pane)?;
                return Some(Change {
                    old: Some(a.state),
                    new: None,
                    kind: a.kind,
                    session_changed: false,
                    msg: None,
                });
            }
            ReportState::Set(s) => s,
        };
        let created = !self.map.contains_key(&pane);
        let a = self
            .map
            .entry(pane)
            .or_insert_with(|| Agent::new(state, now, None));
        let old = (!created).then_some(a.state);
        let state_changed = created || a.state != state;

        a.reported = true;
        a.last_report = r.ts;
        if let Some(k) = r.kind.filter(|k| valid_kind(k)) {
            a.kind = Some(k);
        }
        let blocked = if state == AgentState::Blocked {
            r.blocked
                .or_else(|| a.blocked.clone().filter(|_| !state_changed))
        } else {
            None
        };
        let reported = r.msg.map(|m| sanitize(&m));
        let msg = match reported.clone() {
            Some(m) => Some(m),
            None if state_changed => None,
            None => a.msg.clone(),
        };
        let session_changed = r
            .session_id
            .filter(|s| valid_session_id(s))
            .is_some_and(|s| {
                let changed = a.session_id.as_deref() != Some(&s);
                a.session_id = Some(s);
                changed
            });
        if let Some(m) = reported.clone() {
            history::push(&mut a.history, m);
        }
        let content_changed = blocked != a.blocked || msg != a.msg;
        a.blocked = blocked;
        a.msg = msg;

        if state_changed {
            a.state = state;
            a.since = now;
            match state {
                AgentState::Working | AgentState::Idle => a.unseen = false,
                _ if !seen => a.unseen = true,
                _ => {}
            }
        }
        (state_changed || content_changed || session_changed).then_some(Change {
            old,
            new: Some(state),
            kind: a.kind.clone(),
            session_changed,
            msg: reported,
        })
    }

    /// Make sure `pane` has a record of `kind`. True when anything changed.
    pub(crate) fn ensure(
        &mut self,
        pane: PaneId,
        kind: &str,
        binding: Option<Binding>,
        now: Instant,
    ) -> bool {
        if let Some(a) = self.map.get_mut(&pane) {
            // A record bound to another process is stale; replace it.
            if binding.is_none() || a.binding.is_none() || a.binding == binding {
                if a.kind.is_some() || !valid_kind(kind) {
                    return false;
                }
                a.kind = Some(kind.to_string());
                return true;
            }
        }
        let mut a = Agent::new(AgentState::Idle, now, binding);
        a.kind = valid_kind(kind).then(|| kind.to_string());
        self.scan.prompted.remove(&pane);
        self.map.insert(pane, a);
        true
    }

    /// The text of `agent prompt` was typed: the agent is `working` from now.
    /// `None` when it already was. Not a report, so screen detection still
    /// judges the record.
    pub(crate) fn mark_working(&mut self, pane: PaneId, now: Instant) -> Option<Change> {
        let a = self.map.get_mut(&pane)?;
        a.source = Some(Source::Prompt);
        a.since = now;
        if a.state == AgentState::Working {
            return None;
        }
        let old = a.state;
        a.state = AgentState::Working;
        a.unseen = false;
        a.blocked = None;
        a.msg = None;
        Some(Change {
            old: Some(old),
            new: Some(AgentState::Working),
            kind: a.kind.clone(),
            session_changed: false,
            msg: None,
        })
    }

    /// Clear `unseen` on every record of the pane. True when any was set.
    pub(crate) fn mark_seen(&mut self, pane: PaneId) -> bool {
        self.map.get_mut(&pane).is_some_and(|a| {
            let kids = a.children.values_mut();
            let any = kids.fold(false, |any, c| std::mem::take(&mut c.unseen) | any);
            std::mem::take(&mut a.unseen) | any
        })
    }

    /// Replace the root's progress and title with what a report carried.
    /// True when they changed.
    pub(crate) fn decorate(&mut self, pane: PaneId, x: &Extra) -> bool {
        let Some(a) = self.map.get_mut(&pane) else {
            return false;
        };
        let changed = (a.progress, &a.title) != (x.progress, &x.title);
        a.progress = x.progress;
        a.title.clone_from(&x.title);
        changed
    }

    /// Apply a report for the child record `x.id` (never the root) of a pane
    /// that has a root record: the record is replaced whole, `clear` removes
    /// it and its descendants, and a pane at [`MAX_RECORDS`] drops a new one.
    pub(crate) fn apply_child(
        &mut self,
        pane: PaneId,
        r: &Report,
        x: &Extra,
        seen: bool,
        now: Instant,
    ) -> Option<Change> {
        let a = self.map.get_mut(&pane)?;
        let kind = a.kind.clone();
        let change = |old, new, msg| Change {
            old,
            new,
            kind: kind.clone(),
            session_changed: false,
            msg,
        };
        let ReportState::Set(state) = r.state else {
            let old = a.children.remove(&x.id)?.state;
            let below = format!("{}/", x.id);
            a.children.retain(|id, _| !id.starts_with(&below));
            return Some(change(Some(old), None, None));
        };
        let prev = a.children.get(&x.id);
        if prev.is_none() && a.children.len() + 1 >= MAX_RECORDS {
            return None;
        }
        let moved = prev.is_none_or(|p| p.state != state);
        let msg = r.msg.as_deref().map(sanitize);
        let next = Child {
            state,
            blocked: r.blocked.clone().filter(|_| state == AgentState::Blocked),
            msg: msg.clone(),
            title: x.title.clone(),
            progress: x.progress,
            since: prev.filter(|_| !moved).map_or(now, |p| p.since),
            unseen: match state {
                AgentState::Working | AgentState::Idle => false,
                _ if moved => !seen,
                _ => prev.is_some_and(|p| p.unseen),
            },
        };
        let old = prev.map(|p| p.state);
        let changed = prev != Some(&next);
        a.children.insert(x.id.clone(), next);
        changed.then(|| change(old, Some(state), msg))
    }

    /// A new prompt or the foreground process's exit: drop the pane's
    /// `working` and `blocked` records. A root OSC 7501 made goes too when it
    /// is `idle` or running and nothing is left under it; a running one with
    /// children falls back to `idle`. Each drop is returned with its `id` and
    /// the change it makes.
    pub(crate) fn drop_running(&mut self, pane: PaneId) -> Vec<(String, Change)> {
        let Some(a) = self.map.get_mut(&pane) else {
            return Vec::new();
        };
        let kind = a.kind.clone();
        let gone = |old, new| Change {
            old: Some(old),
            new,
            kind: kind.clone(),
            session_changed: false,
            msg: None,
        };
        let mut dropped = Vec::new();
        a.children.retain(|id, c| {
            let keep = !is_running(c.state);
            if !keep {
                dropped.push((id.clone(), gone(c.state, None)));
            }
            keep
        });
        if a.source != Some(Source::Osc) {
            return dropped;
        }
        // ponytail: the record loses its binding, so a later report on a
        // surviving root is not swept when its own process exits.
        a.binding = None;
        let (old, bare) = (a.state, a.children.is_empty());
        if bare && (is_running(old) || old == AgentState::Idle) {
            self.remove(pane);
            dropped.push((String::new(), gone(old, None)));
        } else if is_running(old) {
            (a.state, a.blocked, a.msg) = (AgentState::Idle, None, None);
            (a.progress, a.title) = (None, None);
            dropped.push((String::new(), gone(old, Some(AgentState::Idle))));
        }
        dropped
    }

    /// The progress and title of the pane's record `id` (`""` is the root).
    pub(crate) fn decoration(&self, pane: PaneId, id: &str) -> (Option<u8>, Option<String>) {
        let Some(a) = self.map.get(&pane) else {
            return (None, None);
        };
        match a.children.get(id) {
            Some(c) => (c.progress, c.title.clone()),
            None if id.is_empty() => (a.progress, a.title.clone()),
            None => (None, None),
        }
    }

    /// The pane's records, root first: its id (`""` for the root) and, for a
    /// child, the record.
    pub(crate) fn records(&self, pane: PaneId) -> Vec<(String, Option<&Child>)> {
        self.map.get(&pane).map_or_else(Vec::new, |a| {
            let kids = a.children.iter().map(|(id, c)| (id.clone(), Some(c)));
            std::iter::once((String::new(), None)).chain(kids).collect()
        })
    }

    /// Bell or OSC 9/777 on a pane that never reported (spec §3.3). True when
    /// the record changed.
    pub(crate) fn attention(&mut self, pane: PaneId, msg: Option<String>) -> bool {
        let Some(a) = self.map.get_mut(&pane).filter(|a| !a.reported) else {
            return false;
        };
        let msg = msg.map(|m| sanitize(&m));
        let changed = !a.unseen || msg.as_ref().is_some_and(|m| a.msg.as_ref() != Some(m));
        a.unseen = true;
        if msg.is_some() {
            a.msg = msg;
        }
        // A bell is no state: it names the source only when nothing does.
        if changed && a.source.is_none() {
            a.source = Some(Source::Bell);
        }
        changed
    }

    pub(crate) fn set_source(&mut self, pane: PaneId, source: Source) {
        if let Some(a) = self.map.get_mut(&pane) {
            a.source = Some(source);
        }
    }

    pub(crate) fn remove(&mut self, pane: PaneId) -> Option<Agent> {
        self.scan.prompted.remove(&pane);
        self.map.remove(&pane)
    }

    pub(crate) fn get(&self, pane: PaneId) -> Option<&Agent> {
        self.map.get(&pane)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (PaneId, &Agent)> {
        self.map.iter().map(|(p, a)| (*p, a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(state: ReportState, ts: u64) -> Report {
        Report {
            state,
            kind: None,
            msg: None,
            blocked: None,
            session_id: None,
            ts,
        }
    }

    fn set(s: AgentState, ts: u64) -> Report {
        report(ReportState::Set(s), ts)
    }

    const P: PaneId = PaneId(1);

    fn with(state: AgentState, ts: u64) -> (Agents, Instant) {
        let now = Instant::now();
        let mut ag = Agents::default();
        ag.apply(P, set(state, ts), true, now);
        (ag, now)
    }

    #[test]
    fn parse_names() {
        assert_eq!(
            ReportState::parse("completed"),
            Some(ReportState::Set(AgentState::Done))
        );
        assert_eq!(ReportState::parse("exited"), Some(ReportState::Clear));
        assert_eq!(ReportState::parse("nope"), None);
    }

    #[test]
    fn done_while_unseen_sets_unseen() {
        let (mut ag, now) = with(AgentState::Working, 5);
        let c = ag.apply(P, set(AgentState::Done, 10), false, now);
        assert_eq!(
            c,
            Some(Change {
                old: Some(AgentState::Working),
                new: Some(AgentState::Done),
                kind: None,
                session_changed: false,
                msg: None
            })
        );
        assert!(ag.get(P).unwrap().unseen);
    }

    #[test]
    fn late_report_dropped() {
        let (mut ag, now) = with(AgentState::Done, 20);
        assert_eq!(ag.apply(P, set(AgentState::Working, 10), true, now), None);
        assert_eq!(ag.get(P).unwrap().state, AgentState::Done);
    }

    #[test]
    fn same_report_noop() {
        let (mut ag, now) = with(AgentState::Working, 1);
        assert_eq!(ag.apply(P, set(AgentState::Working, 2), true, now), None);
        let mut r = set(AgentState::Working, 3);
        r.msg = Some("x".into());
        assert!(ag.apply(P, r.clone(), true, now).is_some());
        r.ts = 4;
        assert_eq!(ag.apply(P, r, true, now), None);
    }

    #[test]
    fn working_clears_unseen() {
        let (mut ag, now) = with(AgentState::Working, 1);
        ag.apply(P, set(AgentState::Blocked, 2), false, now);
        assert!(ag.get(P).unwrap().unseen);
        ag.apply(P, set(AgentState::Working, 3), false, now);
        assert!(!ag.get(P).unwrap().unseen);
    }

    #[test]
    fn clear_removes() {
        let (mut ag, now) = with(AgentState::Working, 1);
        let c = ag.apply(P, report(ReportState::Clear, 2), true, now);
        assert_eq!(
            c,
            Some(Change {
                old: Some(AgentState::Working),
                new: None,
                kind: None,
                session_changed: false,
                msg: None
            })
        );
        assert!(ag.get(P).is_none());
    }

    #[test]
    fn invalid_kind_ignored() {
        let now = Instant::now();
        let mut ag = Agents::default();
        let mut r = set(AgentState::Idle, 1);
        r.kind = Some("a b".into());
        ag.apply(P, r, true, now);
        assert_eq!(ag.get(P).unwrap().kind, None);
    }

    #[test]
    fn session_change_reported() {
        let (mut ag, now) = with(AgentState::Working, 1);
        let mut r = set(AgentState::Working, 2);
        r.session_id = Some("abc-1".into());
        let c = ag.apply(P, r, true, now).unwrap();
        assert!(c.session_changed);
    }

    /// Spec §2.7 at the store: an OSC 7501 `msg` (base64) and an OSC 9/777
    /// text are sanitised like a CLI `--msg`; an OSC 7501 `app` that is not
    /// a kind name is dropped, and a `msg` with a control character is too.
    #[test]
    fn osc_texts_are_sanitised_when_stored() {
        use base64::Engine as _;
        let encode = |s| base64::engine::general_purpose::STANDARD.encode(s);
        let evil = "A\x1b[31m\x07\u{85}B#(touch X)##[range=user|x]";
        let want = "A[31mB_(touch X)####[range=user|x]";
        let osc_msg = |text| {
            let body = format!("state=blocked:msg={}:app=a b", encode(text));
            let Some(osc::Osc7501::Report {
                state, msg, app, ..
            }) = osc::parse(body.as_bytes())
            else {
                panic!("a report");
            };
            assert_eq!(app, None);
            (state, msg)
        };
        assert_eq!(osc_msg(evil).1, None);
        let (state, msg) = osc_msg("AB#(touch X)##[range=user|x]");
        let mut r = report(state, 1);
        r.msg = msg;
        let mut ag = Agents::default();
        ag.apply(P, r, false, Instant::now());
        let stored = ag.get(P).and_then(|a| a.msg.as_deref());
        assert_eq!(stored, Some("AB_(touch X)####[range=user|x]"));

        let mut ag = Agents::default();
        ag.ensure(P, "claude", None, Instant::now());
        assert!(ag.attention(P, Some(evil.into())));
        assert_eq!(ag.get(P).and_then(|a| a.msg.as_deref()), Some(want));
    }

    #[test]
    fn attention_on_unreported_only() {
        let now = Instant::now();
        let mut ag = Agents::default();
        assert!(ag.ensure(P, "claude", None, now));
        assert!(ag.attention(P, Some("hi".into())));
        let a = ag.get(P).unwrap();
        assert!(a.unseen);
        assert_eq!(a.msg.as_deref(), Some("hi"));
        assert!(!ag.attention(P, Some("hi".into())));
        assert_eq!(ag.get(P).unwrap().source, Some(Source::Bell));
        assert!(ag.mark_seen(P));
        assert!(!ag.mark_seen(P));

        let (mut ag, _) = with(AgentState::Working, 1);
        assert!(!ag.attention(P, Some("hi".into())));
        assert!(!ag.get(P).unwrap().unseen);
    }

    #[test]
    fn a_bell_does_not_overwrite_the_source() {
        let now = Instant::now();
        let mut ag = Agents::default();
        ag.ensure(P, "claude", None, now);
        let src = Source::Screen {
            file: "f".into(),
            rule: "r".into(),
        };
        ag.set_source(P, src.clone());
        assert!(ag.attention(P, Some("hi".into())));
        assert_eq!(ag.get(P).unwrap().source, Some(src));
    }

    #[test]
    fn ensure_is_idempotent_and_remove_returns() {
        let now = Instant::now();
        let mut ag = Agents::default();
        assert!(ag.ensure(P, "claude", None, now));
        assert!(!ag.ensure(P, "claude", None, now));
        assert_eq!(ag.iter().count(), 1);
        assert!(ag.remove(P).is_some());
        assert!(ag.remove(P).is_none());
    }

    #[test]
    fn a_change_carries_the_reports_own_msg() {
        let (mut ag, now) = with(AgentState::Blocked, 1);
        let mut r = set(AgentState::Blocked, 2);
        r.msg = Some("X".into());
        assert_eq!(ag.apply(P, r, true, now).unwrap().msg.as_deref(), Some("X"));
        let mut r = set(AgentState::Blocked, 3);
        r.blocked = Some("permission".into());
        let c = ag.apply(P, r, true, now).unwrap();
        assert_eq!(
            (c.msg, ag.get(P).unwrap().msg.as_deref()),
            (None, Some("X"))
        );
    }

    fn child(id: &str, progress: Option<u8>, title: Option<&str>) -> Extra {
        Extra {
            id: id.into(),
            progress,
            title: title.map(String::from),
        }
    }

    /// A pane with a root record and the child `id` in `state`.
    fn with_child(id: &str, state: AgentState) -> (Agents, Instant) {
        let (mut ag, now) = with(AgentState::Working, 1);
        let x = child(id, None, None);
        ag.apply_child(P, &set(state, 2), &x, true, now);
        (ag, now)
    }

    fn ids(ag: &Agents) -> Vec<String> {
        ag.records(P).into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn a_child_is_replaced_whole_by_each_report() {
        let (mut ag, now) = with(AgentState::Working, 1);
        let x = child("a/b", Some(40), Some("build"));
        let c = ag.apply_child(P, &set(AgentState::Working, 2), &x, true, now);
        assert_eq!(
            c.map(|c| (c.old, c.new)),
            Some((None, Some(AgentState::Working)))
        );
        let got = &ag.get(P).unwrap().children["a/b"];
        assert_eq!(
            (got.progress, got.title.as_deref()),
            (Some(40), Some("build"))
        );
        let c = ag.apply_child(
            P,
            &set(AgentState::Working, 3),
            &child("a/b", None, None),
            true,
            now,
        );
        assert!(c.is_some(), "the lost progress and title are a change");
        let got = &ag.get(P).unwrap().children["a/b"];
        assert_eq!((got.progress, got.title.clone()), (None, None));
        assert_eq!(
            ag.apply_child(
                P,
                &set(AgentState::Working, 4),
                &child("a/b", None, None),
                true,
                now
            ),
            None
        );
        assert_eq!(ids(&ag), ["", "a/b"]);
    }

    #[test]
    fn clearing_a_record_removes_its_children_too() {
        let (mut ag, now) = with_child("a", AgentState::Working);
        ag.apply_child(
            P,
            &set(AgentState::Working, 3),
            &child("a/b", None, None),
            true,
            now,
        );
        ag.apply_child(
            P,
            &set(AgentState::Working, 3),
            &child("ab", None, None),
            true,
            now,
        );
        let clear = report(ReportState::Clear, 4);
        let c = ag.apply_child(P, &clear, &child("a", None, None), true, now);
        assert_eq!(
            c.map(|c| (c.old, c.new)),
            Some((Some(AgentState::Working), None))
        );
        assert_eq!(ids(&ag), ["", "ab"]);
        assert_eq!(
            ag.apply_child(P, &clear, &child("a", None, None), true, now),
            None
        );
    }

    #[test]
    fn a_pane_keeps_at_most_256_records() {
        let (mut ag, now) = with(AgentState::Working, 1);
        for n in 0..300 {
            ag.apply_child(
                P,
                &set(AgentState::Idle, 2),
                &child(&format!("c{n}"), None, None),
                true,
                now,
            );
        }
        assert_eq!(ids(&ag).len(), 256);
        // An existing record can still be replaced, and room comes back.
        let x = child("c0", None, None);
        assert!(
            ag.apply_child(P, &set(AgentState::Working, 3), &x, true, now)
                .is_some()
        );
        ag.apply_child(P, &report(ReportState::Clear, 4), &x, true, now);
        let y = child("new", None, None);
        assert!(
            ag.apply_child(P, &set(AgentState::Idle, 5), &y, true, now)
                .is_some()
        );
    }

    #[test]
    fn the_root_is_decorated_and_redecorated() {
        let (mut ag, _) = with(AgentState::Working, 1);
        assert!(ag.decorate(P, &child("", Some(5), Some("t"))));
        assert!(!ag.decorate(P, &child("", Some(5), Some("t"))));
        let a = ag.get(P).unwrap();
        assert_eq!((a.progress, a.title.as_deref()), (Some(5), Some("t")));
        assert!(ag.decorate(P, &child("", None, None)));
        assert_eq!(ag.get(P).unwrap().title, None);
    }

    #[test]
    fn the_pane_ranks_as_its_most_urgent_record() {
        let (mut ag, _) = with_child("a", AgentState::Blocked);
        assert_eq!(rank(ag.get(P).unwrap()), Rank::Blocked);
        let (ag2, _) = with_child("a", AgentState::Error);
        assert_eq!(rank(ag2.get(P).unwrap()), Rank::Error);
        ag.remove(P);
        let now = Instant::now();
        // A child that finished unseen outranks a working root; once seen it does not.
        ag.apply(P, set(AgentState::Working, 1), true, now);
        ag.apply_child(
            P,
            &set(AgentState::Done, 2),
            &child("a", None, None),
            false,
            now,
        );
        assert_eq!(rank(ag.get(P).unwrap()), Rank::Unseen);
        assert!(ag.mark_seen(P));
        assert_eq!(rank(ag.get(P).unwrap()), Rank::Working);
    }

    #[test]
    fn a_new_prompt_drops_working_and_blocked_records_only() {
        let (mut ag, now) = with_child("run", AgentState::Working);
        ag.set_source(P, Source::Osc);
        for (id, st) in [
            ("wait", AgentState::Blocked),
            ("ok", AgentState::Done),
            ("bad", AgentState::Error),
        ] {
            ag.apply_child(P, &set(st, 3), &child(id, None, None), true, now);
        }
        let dropped = ag.drop_running(P);
        let mut gone: Vec<_> = dropped.iter().map(|(id, c)| (id.as_str(), c.new)).collect();
        gone.sort_by_key(|g| g.0);
        assert_eq!(
            gone,
            [("", Some(AgentState::Idle)), ("run", None), ("wait", None)]
        );
        assert_eq!(ids(&ag), ["", "bad", "ok"]);
        // Nothing running is left: nothing more to drop.
        assert!(ag.drop_running(P).is_empty());
    }

    #[test]
    fn an_idle_root_with_nothing_under_it_goes_with_the_last_child() {
        let (mut ag, now) = with(AgentState::Idle, 1);
        ag.set_source(P, Source::Osc);
        ag.apply_child(
            P,
            &set(AgentState::Working, 2),
            &child("a", None, None),
            true,
            now,
        );
        assert_eq!(ag.drop_running(P).len(), 2);
        assert!(ag.get(P).is_none());
        let (mut ag, _) = with(AgentState::Done, 1);
        ag.set_source(P, Source::Osc);
        assert!(ag.drop_running(P).is_empty());
        assert!(ag.get(P).is_some());
    }

    #[test]
    fn a_dropped_root_with_nothing_left_takes_the_record_with_it() {
        let (mut ag, _) = with(AgentState::Working, 1);
        ag.set_source(P, Source::Osc);
        let gone = ag.drop_running(P);
        assert_eq!(
            gone.iter()
                .map(|(id, c)| (id.as_str(), c.new))
                .collect::<Vec<_>>(),
            [("", None)]
        );
        assert!(ag.get(P).is_none());
    }

    #[test]
    fn a_root_that_did_not_come_from_osc_stays() {
        let (mut ag, _) = with(AgentState::Working, 1);
        assert!(ag.drop_running(P).is_empty());
        assert_eq!(ag.get(P).unwrap().state, AgentState::Working);
    }
}
