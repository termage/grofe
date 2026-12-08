//! `agent report|list|next|seen` (spec §10): the command handlers over the
//! agent store; the state change itself is `dispatch::agent`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::cmd::{AgentCmd, AgentReport, Resolve, Target, expand};
use crate::protocol::ClientCtx;
use crate::server::agents::{Rank, Report, ReportState, rank};
use crate::server::dispatch::options::{FormatCtx, ServerVars};
use crate::server::dispatch::{agent, agent_control, agent_new};
use crate::server::render::Level;
use crate::server::{State, clients};
use crate::types::PaneId;

const LIST_FORMAT: &str = "#{pane_id} #{agent_kind} #{agent_state}";

pub(crate) fn run(state: &mut State, ctx: &ClientCtx, c: AgentCmd) -> Result<String, String> {
    match c {
        AgentCmd::Report(r) => report(state, ctx, r),
        AgentCmd::List { format } => Ok(list(state, format.as_deref().unwrap_or(LIST_FORMAT))),
        AgentCmd::Next => next(state, ctx),
        AgentCmd::Seen { target, all } => seen(state, ctx, &target, all),
        AgentCmd::New(c) => agent_new::run(state, ctx, c),
        AgentCmd::Prompt(c) => agent_control::prompt(state, ctx, c),
        AgentCmd::Read { target, lines } => agent_control::read(state, ctx, &target, lines),
        AgentCmd::Explain { target } => agent_control::explain(state, ctx, &target),
    }
}

fn report(state: &mut State, ctx: &ClientCtx, r: AgentReport) -> Result<String, String> {
    let parsed =
        ReportState::parse(&r.state).ok_or_else(|| format!("unknown agent state: {}", r.state))?;
    let pane = state.model.resolve_pane(&r.target, ctx)?;
    let ts = r.ts.unwrap_or_else(now_micros);
    let report = Report {
        state: parsed,
        kind: r.kind,
        msg: r.msg,
        blocked: r.blocked,
        session_id: r.session_id,
        ts,
    };
    agent::apply(state, pane, report);
    Ok(String::new())
}

fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
}

/// One line per record of each agent pane, most urgent pane first, a pane's
/// root before its children.
fn list(state: &State, format: &str) -> String {
    let mut out = String::new();
    for p in state.agents.by_urgency() {
        if !state.model.panes.contains_key(&p) {
            continue;
        }
        let vars = FormatCtx::new(&state.model, p);
        for (id, _) in state.agents.records(p) {
            let vars = ServerVars::fresh(state, p, &vars).for_record(&id);
            out += &format!("{}\n", expand(format, &vars));
        }
    }
    out
}

/// Jumps to the most urgent pane that needs attention, oldest first
/// within a rank (the order `by_urgency` gives).
fn next(state: &mut State, ctx: &ClientCtx) -> Result<String, String> {
    let target = state.agents.by_urgency().into_iter().find(|p| {
        state
            .agents
            .get(*p)
            .is_some_and(|a| rank(a) <= Rank::Unseen)
    });
    match target {
        Some(pane) => agent::jump(state, ctx, pane).map(|()| String::new()),
        None => none_needs_you(state, ctx),
    }
}

/// A client that pressed the key sees the answer on its status line; a CLI
/// call gets it as output.
fn none_needs_you(state: &mut State, ctx: &ClientCtx) -> Result<String, String> {
    match ctx.client.filter(|id| state.clients.contains_key(id)) {
        Some(id) => {
            clients::show_message_as(state, id, "no agent needs you", Level::Info);
            Ok(String::new())
        }
        None => Ok("no agent needs you\n".to_string()),
    }
}

fn seen(state: &mut State, ctx: &ClientCtx, target: &Target, all: bool) -> Result<String, String> {
    let panes: Vec<PaneId> = if all {
        state.agents.iter().map(|(p, _)| p).collect()
    } else {
        vec![state.model.resolve_pane(target, ctx)?]
    };
    let mut changed = false;
    for pane in panes {
        changed |= state.agents.mark_seen(pane);
    }
    if changed {
        clients::mark_all_dirty(state);
    }
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::agents::AgentState;

    /// A server with two windows in one session; returns their panes.
    fn two_panes() -> (State, ClientCtx, PaneId, PaneId) {
        let mut state = crate::server::test_state();
        let ctx = crate::server::test_ctx();
        for words in [
            &["new-session", "-d", "-s", "a"][..],
            &["new-window", "-d"][..],
        ] {
            let argv: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            crate::server::dispatch::run(&mut state, &ctx, &argv).expect("setup");
        }
        let mut panes: Vec<PaneId> = state.model.panes.keys().copied().collect();
        panes.sort();
        (state, ctx, panes[0], panes[1])
    }

    fn rep(state: &str, pane: Option<PaneId>, kind: &str) -> AgentCmd {
        AgentCmd::Report(AgentReport {
            state: state.into(),
            target: pane.map_or(Target::Current, |p| {
                Target::Pane(crate::cmd::PaneRef {
                    session: crate::cmd::SessionRef::Current,
                    window: crate::cmd::WindowRef::Current,
                    pane: crate::cmd::PanePart::Id(p),
                })
            }),
            kind: Some(kind.into()),
            msg: None,
            blocked: None,
            session_id: None,
            ts: Some(1),
        })
    }

    #[tokio::test]
    async fn list_urgency_order() {
        let (mut state, ctx, a, b) = two_panes();
        run(&mut state, &ctx, rep("idle", Some(b), "pi")).expect("report");
        run(&mut state, &ctx, rep("blocked", Some(a), "claude")).expect("report");
        let want = format!("{a} claude blocked\n{b} pi idle\n");
        assert_eq!(
            run(&mut state, &ctx, AgentCmd::List { format: None }),
            Ok(want)
        );
    }

    #[tokio::test]
    async fn next_jumps_most_urgent_oldest() {
        let (mut state, ctx, a, b) = two_panes();
        run(&mut state, &ctx, rep("blocked", Some(b), "claude")).expect("report");
        run(&mut state, &ctx, rep("idle", Some(a), "pi")).expect("report");
        assert_eq!(run(&mut state, &ctx, AgentCmd::Next), Ok(String::new()));
        let window = state.model.panes[&b].window;
        let session = state.model.sessions.values().next().expect("session");
        assert_eq!(session.active, window);
    }

    #[tokio::test]
    async fn next_none() {
        let (mut state, ctx, a, _) = two_panes();
        run(&mut state, &ctx, rep("idle", Some(a), "pi")).expect("report");
        assert_eq!(
            run(&mut state, &ctx, AgentCmd::Next),
            Ok("no agent needs you\n".to_string())
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn next_none_from_a_client_is_a_status_message() {
        use crate::server::clients::AttachRequest;
        let (mut state, ctx, a, _) = two_panes();
        run(&mut state, &ctx, rep("idle", Some(a), "pi")).expect("report");
        let accepted = clients::attach(
            &mut state,
            AttachRequest {
                ctx: ClientCtx {
                    client: None,
                    ..ctx.clone()
                },
                size: (100, 40),
                term: "xterm".into(),
                caps: Default::default(),
                pid: None,
                target: Some("a".into()),
                detach_others: false,
                nest: false,
                tty: None,
                created: false,
                extras: Default::default(),
            },
        )
        .expect("attach");
        let from_key = ClientCtx {
            client: Some(accepted.id),
            ..ctx
        };
        assert_eq!(
            run(&mut state, &from_key, AgentCmd::Next),
            Ok(String::new()),
            "nothing for the view mode"
        );
        let shown = clients::messages(&state)
            .next_back()
            .map(|(_, m)| m.clone());
        assert!(shown.is_some_and(|m| m.ends_with("message: no agent needs you")));
    }

    #[tokio::test]
    async fn seen_all() {
        let (mut state, ctx, a, b) = two_panes();
        run(&mut state, &ctx, rep("done", Some(a), "pi")).expect("report");
        run(&mut state, &ctx, rep("done", Some(b), "pi")).expect("report");
        assert!(state.agents.iter().all(|(_, g)| g.unseen));
        let all = AgentCmd::Seen {
            target: Target::Current,
            all: true,
        };
        run(&mut state, &ctx, all).expect("seen");
        assert!(state.agents.iter().all(|(_, g)| !g.unseen));
    }

    #[tokio::test]
    async fn report_default_target_is_ctx_pane() {
        let (mut state, mut ctx, _, b) = two_panes();
        ctx.pane = Some(b);
        run(&mut state, &ctx, rep("working", None, "claude")).expect("report");
        let got: Vec<PaneId> = state.agents.iter().map(|(p, _)| p).collect();
        assert_eq!(got, vec![b]);
        assert_eq!(
            state.agents.get(b).map(|g| g.state),
            Some(AgentState::Working)
        );
    }

    #[tokio::test]
    async fn report_unknown_state_err() {
        let (mut state, ctx, a, _) = two_panes();
        let got = run(&mut state, &ctx, rep("nope", Some(a), "pi"));
        assert!(got.is_err_and(|e| e.contains("nope")));
        assert!(state.agents.get(a).is_none());
    }
}
