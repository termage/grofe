//! The records OSC 7501 reports make under a pane's own: children by `id`
//! path, their replacement, removal and rank inputs.

use std::time::Instant;

use super::{AgentState, Agents, Change, Extra, Report, ReportState, Source, sanitize};
use crate::server::resume::Binding;
use crate::types::PaneId;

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
    /// The pane's foreground process when the report arrived.
    pub binding: Option<Binding>,
}

/// Whether `binding` names a process that has exited.
fn gone(binding: Option<Binding>) -> bool {
    binding.is_some_and(|b| !b.alive())
}

impl Child {
    /// What a list shows for the record: its title, else its `id`.
    pub(crate) fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.title.as_deref().unwrap_or(id)
    }

    /// What it is blocked on, else what it last said.
    pub(crate) fn what(&self) -> Option<&str> {
        self.blocked.as_deref().or(self.msg.as_deref())
    }

    /// The state, then [`Child::what`], then the progress: a list's detail.
    pub(crate) fn detail(&self) -> String {
        let state = self.state.as_str();
        let text = match self.what() {
            Some(what) => format!("{state}: {what}"),
            None => state.to_string(),
        };
        with_progress(text, self.progress)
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

impl Agents {
    /// An OSC 7501 report for the root replaces the record whole: its
    /// progress and title become the report's, and a `msg` or `blocked` it
    /// omits is dropped. True when any of that changed.
    pub(crate) fn decorate(&mut self, pane: PaneId, r: &Report, x: &Extra) -> bool {
        let Some(a) = self.map.get_mut(&pane) else {
            return false;
        };
        let mut changed = (a.progress, &a.title) != (x.progress, &x.title);
        a.progress = x.progress;
        a.title.clone_from(&x.title);
        if r.msg.is_none() {
            changed |= a.msg.take().is_some();
        }
        if r.blocked.is_none() {
            changed |= a.blocked.take().is_some();
        }
        changed
    }

    /// Apply a report for the child record `x.id` (never the root) of a pane
    /// that has a root record: the record is replaced whole, `clear` removes
    /// it and everything below it, and a pane at [`MAX_RECORDS`] drops a new
    /// one. Returns each record that changed or went, with its `id`.
    pub(crate) fn apply_child(
        &mut self,
        pane: PaneId,
        r: &Report,
        x: &Extra,
        seen: bool,
        binding: Option<Binding>,
        now: Instant,
    ) -> Vec<(String, Change)> {
        let Some(a) = self.map.get_mut(&pane) else {
            return Vec::new();
        };
        let kind = a.kind.clone();
        let ReportState::Set(state) = r.state else {
            let below = format!("{}/", x.id);
            let ids: Vec<String> = a
                .children
                .keys()
                .filter(|id| **id == x.id || id.starts_with(&below))
                .cloned()
                .collect();
            return ids
                .into_iter()
                .filter_map(|id| {
                    let c = a.children.remove(&id)?;
                    Some((id, Change::of(Some(c.state), None, kind.clone(), None)))
                })
                .collect();
        };
        let prev = a.children.get(&x.id);
        if prev.is_none() && a.children.len() + 1 >= MAX_RECORDS {
            return Vec::new();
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
            binding,
        };
        let old = prev.map(|p| p.state);
        let changed = prev != Some(&next);
        a.children.insert(x.id.clone(), next);
        if changed {
            vec![(x.id.clone(), Change::of(old, Some(state), kind, msg))]
        } else {
            Vec::new()
        }
    }

    /// Drops the pane's `working` and `blocked` records: all of them on a new
    /// prompt, else those whose bound process has exited. `done`, `error` and
    /// `idle` records stay. A running root OSC 7501 made goes with them when
    /// nothing is left under it, else it falls back to `idle`. Each drop is
    /// returned with its `id`.
    pub(crate) fn drop_running(&mut self, pane: PaneId, prompt: bool) -> Vec<(String, Change)> {
        let Some(a) = self.map.get_mut(&pane) else {
            return Vec::new();
        };
        let kind = a.kind.clone();
        let ended = |state, binding| is_running(state) && (prompt || gone(binding));
        let went = |old, new| Change::of(Some(old), new, kind.clone(), None);
        let mut dropped = Vec::new();
        a.children.retain(|id, c| {
            let keep = !ended(c.state, c.binding);
            if !keep {
                dropped.push((id.clone(), went(c.state, None)));
            }
            keep
        });
        if a.source == Some(Source::Osc) && ended(a.state, a.binding) {
            let old = a.state;
            if a.children.is_empty() {
                self.remove(pane);
                dropped.push((String::new(), went(old, None)));
            } else {
                (a.state, a.blocked, a.msg) = (AgentState::Idle, None, None);
                (a.progress, a.title) = (None, None);
                dropped.push((String::new(), went(old, Some(AgentState::Idle))));
            }
        }
        dropped
    }

    /// Whether the sweep still has something to watch in the pane: a record
    /// of its own bound to a process, or what OSC 7501 reported running.
    pub(crate) fn watching(&self, pane: PaneId) -> bool {
        self.map.get(&pane).is_some_and(|a| {
            let running = |state, binding: Option<Binding>| is_running(state) && binding.is_some();
            match a.source {
                Some(Source::Osc) => {
                    running(a.state, a.binding)
                        || a.children.values().any(|c| running(c.state, c.binding))
                }
                _ => a.binding.is_some(),
            }
        })
    }

    /// Binds the pane's root record to its foreground process, as the OSC
    /// 7501 report that just arrived found it.
    pub(crate) fn bind(&mut self, pane: PaneId, binding: Option<Binding>) {
        if let Some(a) = self.map.get_mut(&pane) {
            a.binding = binding;
        }
    }

    /// The removal of every child of `pane`, for when its root goes.
    pub(crate) fn orphans(&self, pane: PaneId) -> Vec<(String, Change)> {
        let Some(a) = self.map.get(&pane) else {
            return Vec::new();
        };
        let gone = |c: &Child| Change::of(Some(c.state), None, a.kind.clone(), None);
        a.children
            .iter()
            .map(|(id, c)| (id.clone(), gone(c)))
            .collect()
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
}

#[cfg(test)]
mod tests {
    use super::super::tests::{P, report, set, with};
    use super::super::{Rank, rank};
    use super::*;

    /// A pane with a root record and the child `id` in `state`.
    fn with_child(id: &str, state: AgentState) -> (Agents, Instant) {
        let (mut ag, now) = with(AgentState::Working, 1);
        ag.apply_child(
            P,
            &set(state, 2),
            &Extra::new(id, None, None),
            true,
            None,
            now,
        );
        (ag, now)
    }

    fn ids(ag: &Agents) -> Vec<String> {
        ag.records(P).into_iter().map(|(id, _)| id).collect()
    }

    fn put(ag: &mut Agents, st: AgentState, x: &Extra, seen: bool, now: Instant) {
        ag.apply_child(P, &set(st, 3), x, seen, None, now);
    }

    #[test]
    fn a_child_is_replaced_whole_by_each_report() {
        let (mut ag, now) = with(AgentState::Working, 1);
        let x = Extra::new("a/b", Some(40), Some("build"));
        let got = ag.apply_child(P, &set(AgentState::Working, 2), &x, true, None, now);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].0.as_str(), got[0].1.old), ("a/b", None));
        let got = &ag.get(P).unwrap().children["a/b"];
        assert_eq!(
            (got.progress, got.title.as_deref()),
            (Some(40), Some("build"))
        );
        let bare = Extra::new("a/b", None, None);
        let c = ag.apply_child(P, &set(AgentState::Working, 3), &bare, true, None, now);
        assert_eq!(c.len(), 1, "the lost progress and title are a change");
        let got = &ag.get(P).unwrap().children["a/b"];
        assert_eq!((got.progress, got.title.clone()), (None, None));
        let c = ag.apply_child(P, &set(AgentState::Working, 4), &bare, true, None, now);
        assert!(c.is_empty());
        assert_eq!(ids(&ag), ["", "a/b"]);
    }

    #[test]
    fn clearing_a_record_removes_its_children_too() {
        let (mut ag, now) = with_child("a", AgentState::Working);
        for id in ["a/b", "ab"] {
            put(
                &mut ag,
                AgentState::Working,
                &Extra::new(id, None, None),
                true,
                now,
            );
        }
        let clear = report(ReportState::Clear, 4);
        let a = Extra::new("a", None, None);
        let gone = ag.apply_child(P, &clear, &a, true, None, now);
        let mut names: Vec<_> = gone.iter().map(|(id, c)| (id.as_str(), c.new)).collect();
        names.sort_by_key(|n| n.0);
        assert_eq!(names, [("a", None), ("a/b", None)]);
        assert_eq!(ids(&ag), ["", "ab"]);
        assert!(ag.apply_child(P, &clear, &a, true, None, now).is_empty());
    }

    #[test]
    fn clearing_an_id_with_no_record_of_its_own_still_clears_below_it() {
        let (mut ag, now) = with_child("a/b", AgentState::Working);
        let clear = report(ReportState::Clear, 4);
        let gone = ag.apply_child(P, &clear, &Extra::new("a", None, None), true, None, now);
        assert_eq!(gone.len(), 1);
        assert_eq!(ids(&ag), [""]);
    }

    #[test]
    fn a_root_that_goes_orphans_every_child() {
        let (mut ag, now) = with_child("a", AgentState::Working);
        put(
            &mut ag,
            AgentState::Done,
            &Extra::new("b", None, None),
            true,
            now,
        );
        let mut ids: Vec<_> = ag.orphans(P).into_iter().map(|(id, _)| id).collect();
        ids.sort();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn a_pane_keeps_at_most_256_records() {
        let (mut ag, now) = with(AgentState::Working, 1);
        for n in 0..300 {
            let x = Extra::new(&format!("c{n}"), None, None);
            put(&mut ag, AgentState::Idle, &x, true, now);
        }
        assert_eq!(ids(&ag).len(), 256);
        // An existing record can still be replaced, and room comes back.
        let x = Extra::new("c0", None, None);
        assert_eq!(
            ag.apply_child(P, &set(AgentState::Working, 3), &x, true, None, now)
                .len(),
            1
        );
        ag.apply_child(P, &report(ReportState::Clear, 4), &x, true, None, now);
        let y = Extra::new("new", None, None);
        assert_eq!(
            ag.apply_child(P, &set(AgentState::Idle, 5), &y, true, None, now)
                .len(),
            1
        );
    }

    #[test]
    fn the_root_is_decorated_and_redecorated() {
        let (mut ag, now) = with(AgentState::Working, 1);
        let mut r = set(AgentState::Working, 2);
        r.msg = Some("m".into());
        ag.apply(P, r, true, now);
        // A report with no msg replaces the record whole: the old one goes.
        let x = Extra::new("", Some(5), Some("t"));
        assert!(ag.decorate(P, &set(AgentState::Working, 3), &x));
        assert!(!ag.decorate(P, &set(AgentState::Working, 3), &x));
        let a = ag.get(P).unwrap();
        assert_eq!(
            (a.progress, a.title.as_deref(), a.msg.clone()),
            (Some(5), Some("t"), None)
        );
        // A msg the report carries is kept.
        let mut r = set(AgentState::Working, 4);
        r.msg = Some("m".into());
        ag.apply(P, r.clone(), true, now);
        assert!(!ag.decorate(P, &r, &x));
        assert_eq!(ag.get(P).unwrap().msg.as_deref(), Some("m"));
        assert!(ag.decorate(P, &r, &Extra::new("", None, None)));
        assert_eq!(ag.get(P).unwrap().title, None);
    }

    #[test]
    fn a_blocked_reason_is_not_carried_to_a_report_without_one() {
        let (mut ag, now) = with(AgentState::Blocked, 1);
        let mut r = set(AgentState::Blocked, 2);
        r.blocked = Some("auth".into());
        ag.apply(P, r, true, now);
        let next = set(AgentState::Blocked, 3);
        assert!(ag.decorate(P, &next, &Extra::default()));
        ag.apply(P, next, true, now);
        assert_eq!(ag.get(P).unwrap().blocked, None);
    }

    #[test]
    fn the_pane_ranks_as_its_most_urgent_record() {
        let (ag, _) = with_child("a", AgentState::Blocked);
        assert_eq!(rank(ag.get(P).unwrap()), Rank::Blocked);
        let (ag, _) = with_child("a", AgentState::Error);
        assert_eq!(rank(ag.get(P).unwrap()), Rank::Error);
        // A child that finished unseen outranks a working root; once seen it does not.
        let (mut ag, now) = with(AgentState::Working, 1);
        put(
            &mut ag,
            AgentState::Done,
            &Extra::new("a", None, None),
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
        ag.apply(P, set(AgentState::Working, 5), true, now);
        for (id, st) in [
            ("wait", AgentState::Blocked),
            ("ok", AgentState::Done),
            ("bad", AgentState::Error),
        ] {
            put(&mut ag, st, &Extra::new(id, None, None), true, now);
        }
        let dropped = ag.drop_running(P, true);
        let mut gone: Vec<_> = dropped.iter().map(|(id, c)| (id.as_str(), c.new)).collect();
        gone.sort_by_key(|g| g.0);
        assert_eq!(
            gone,
            [("", Some(AgentState::Idle)), ("run", None), ("wait", None)]
        );
        assert_eq!(ids(&ag), ["", "bad", "ok"]);
        assert!(ag.drop_running(P, true).is_empty());
    }

    /// A process that is not there.
    const GONE: Option<Binding> = Some(Binding {
        pid: i32::MAX,
        start_time: 1,
    });

    #[test]
    fn a_root_a_child_made_and_an_explicit_idle_root_both_stay_when_the_child_goes() {
        let (mut ag, now) = (Agents::default(), Instant::now());
        ag.ensure(P, "", None, now);
        ag.set_source(P, Source::Osc);
        put(
            &mut ag,
            AgentState::Working,
            &Extra::new("a", None, None),
            true,
            now,
        );
        assert_eq!(ag.drop_running(P, true).len(), 1);
        assert_eq!(ids(&ag), [""]);

        let (mut ag, _) = with(AgentState::Done, 1);
        ag.set_source(P, Source::Osc);
        assert!(ag.drop_running(P, true).is_empty());
        assert!(ag.get(P).is_some());
    }

    #[test]
    fn running_records_end_with_their_process_and_the_rest_stay() {
        let (mut ag, now) = with(AgentState::Idle, 1);
        ag.set_source(P, Source::Osc);
        let live = Binding::of(std::process::id() as i32);
        for (id, st, binding) in [
            ("dead-run", AgentState::Working, GONE),
            ("dead-wait", AgentState::Blocked, GONE),
            ("dead-done", AgentState::Done, GONE),
            ("dead-err", AgentState::Error, GONE),
            ("live-run", AgentState::Working, live),
        ] {
            let x = Extra::new(id, None, None);
            ag.apply_child(P, &set(st, 3), &x, true, binding, now);
        }
        assert!(ag.watching(P));
        let mut gone: Vec<_> = ag.drop_running(P, false).into_iter().map(|g| g.0).collect();
        gone.sort();
        assert_eq!(gone, ["dead-run", "dead-wait"]);
        assert_eq!(ids(&ag), ["", "dead-done", "dead-err", "live-run"]);
        // Only a running record with a process is worth watching.
        ag.drop_running(P, true);
        assert!(!ag.watching(P));
    }

    #[test]
    fn a_stale_root_replaced_keeps_what_was_reported_below_it() {
        let (mut ag, now) = with(AgentState::Working, 1);
        ag.bind(P, GONE);
        put(
            &mut ag,
            AgentState::Done,
            &Extra::new("kept", None, None),
            true,
            now,
        );
        assert!(ag.ensure(P, "claude", Binding::of(std::process::id() as i32), now));
        assert_eq!(ids(&ag), ["", "kept"]);
    }

    #[test]
    fn a_dropped_running_root_with_nothing_left_takes_the_record_with_it() {
        let (mut ag, _) = with(AgentState::Working, 1);
        ag.set_source(P, Source::Osc);
        let gone = ag.drop_running(P, true);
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
        assert!(ag.drop_running(P, true).is_empty());
        assert_eq!(ag.get(P).unwrap().state, AgentState::Working);
    }
}
