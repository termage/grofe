//! The command palette (`command-palette`, `prefix C-Space`): one filtered
//! list of every bound key, grofe command and Lua action. Built on the shared
//! list widget; the key menu stays key-to-run.

use std::collections::BTreeMap;
use std::time::Instant;

mod draw;
mod rows;
#[cfg(test)]
mod tests;

pub use draw::PaletteOverlay;
pub(crate) use rows::Action;
use rows::{CommandInfo, RECENT, Row, Run};

use crate::protocol::Dialect;
use crate::server::State;
use crate::server::clients;
use crate::server::input::{Input, InputHook, Key, KeyCode, Mods, Routed};
use crate::server::keymenu;
use crate::server::listview::{ListAction, ListState};
use crate::server::picker;
use crate::types::ClientId;

/// Open palettes per client, the entries run lately and the Lua actions.
/// Lives on `State.palettes`.
#[derive(Default)]
pub struct Palettes {
    open: BTreeMap<ClientId, Palette>,
    /// Ids of the entries run from a palette, newest first.
    recent: Vec<String>,
    pub(crate) actions: Vec<Action>,
}

impl Palettes {
    pub fn is_open(&self, id: ClientId) -> bool {
        self.open.contains_key(&id)
    }

    fn note_run(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(RECENT);
    }
}

struct Palette {
    rows: Vec<Row>,
    /// Each row's [`Row::haystack`], made once when the palette opens.
    texts: Vec<String>,
    ui: ListState,
}

impl Palette {
    fn shown(&self, recent: &[String]) -> Vec<usize> {
        rows::shown(&self.rows, &self.texts, &self.ui.query, recent)
    }
}

/// `usage` without the verb and its alias: what follows them.
fn usage_args(usage: &str) -> String {
    let rest = usage.split_once(' ').map_or("", |(_, rest)| rest);
    match rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((_, args)) => args.trim_start().to_string(),
        None => rest.to_string(),
    }
}

/// Verbs that take a number, not a person: Lua's own plumbing.
const HIDDEN_VERBS: &[&str] = &["lua-call", "action"];

/// Every verb of the command table with its usage and whether it needs
/// arguments to run.
fn command_infos() -> Vec<CommandInfo> {
    let specs = crate::compat::tmux::specs();
    crate::cmd::parse::verbs()
        .filter(|(name, _)| !HIDDEN_VERBS.contains(name))
        .map(|(name, min)| {
            let spec = specs.iter().find(|s| s.name == name);
            CommandInfo {
                argv: vec![name.to_string()],
                usage: spec.map_or_else(String::new, |s| usage_args(s.line)),
                needs_args: spec.map_or(min, |s| s.min_args()) > 0,
            }
        })
        .collect()
}

/// Tables in the order their bindings are listed: `prefix`, `root`, the rest.
fn table_order(state: &State) -> Vec<String> {
    let mut names: Vec<String> = state
        .registry
        .key_tables
        .table_names()
        .map(String::from)
        .collect();
    names.sort_by_key(|n| (n != "prefix", n != "root", n.clone()));
    names
}

/// Opens the palette on `client`, over every key table, or over the
/// bindings of `table` alone.
pub fn open(state: &mut State, client: ClientId, table: Option<&str>) -> Result<(), String> {
    if !state.clients.contains_key(&client) {
        return Err("no client".to_string());
    }
    let tables = match table {
        Some(t) if !state.registry.key_tables.exists(t) => {
            return Err(format!("unknown key table: {t}"));
        }
        Some(t) => vec![t.to_string()],
        None => table_order(state),
    };
    let bindings = tables
        .iter()
        .flat_map(|t| rows::binding_rows(t, keymenu::rows_for(state, client, t)))
        .collect();
    let (actions, commands) = match table {
        Some(_) => (Vec::new(), Vec::new()),
        None => (
            rows::action_rows(&state.palettes.actions),
            rows::command_rows(command_infos()),
        ),
    };
    let rows = rows::assemble(bindings, actions, commands);
    let texts = rows.iter().map(Row::haystack).collect();
    // One overlay at a time: these close their own.
    keymenu::client_gone(state, client);
    picker::client_gone(state, client);
    state.palettes.open.insert(
        client,
        Palette {
            rows,
            texts,
            ui: ListState::default(),
        },
    );
    clients::mark_dirty(state, client);
    Ok(())
}

fn close(state: &mut State, client: ClientId) {
    state.palettes.open.remove(&client);
    clients::mark_dirty(state, client);
}

/// A client that detached takes its palette with it.
pub fn client_gone(state: &mut State, id: ClientId) {
    state.palettes.open.remove(&id);
}

/// Registers action `name` (a later one of the same name replaces it).
/// True when it replaced one.
pub(crate) fn add_action(state: &mut State, action: Action) -> bool {
    let actions = &mut state.palettes.actions;
    let before = actions.len();
    actions.retain(|a| a.name != action.name);
    let replaced = actions.len() != before;
    actions.push(action);
    replaced
}

/// Drops the action whose callback is `id`.
pub(crate) fn forget_action(state: &mut State, id: u32) {
    state.palettes.actions.retain(|a| a.id != id);
}

/// Drops every action, with the Lua runtime that owned them.
pub(crate) fn clear_actions(state: &mut State) {
    state.palettes.actions.clear();
}

/// Runs action `name` for the press `ctx` (`action <name>`).
pub(crate) fn run_action(
    state: &mut State,
    ctx: &crate::protocol::ClientCtx,
    name: &str,
) -> Result<String, String> {
    let action = state
        .palettes
        .actions
        .iter()
        .find(|a| a.name == name)
        .cloned()
        .ok_or_else(|| format!("unknown action: {name}"))?;
    let payload = if action.args.is_empty() {
        crate::lua::api::Payload::None
    } else {
        crate::lua::api::Payload::Event(serde_json::json!(action.args))
    };
    // Only a client's key press is one; a CLI call has none.
    let press = ctx.client.map(|_| ctx);
    crate::server::lua_host::call_for(state, press, action.id, payload);
    Ok(String::new())
}

/// What Enter on a row routes, when the hook does not press a key for it.
fn route_run(run: &Run) -> Option<Routed> {
    let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let cmd = match run {
        Run::Bound { .. } => return None,
        Run::Command {
            argv: a,
            needs_args: false,
        } => a.clone(),
        Run::Command { argv: a, .. } => {
            argv(&["command-prompt", "-I", &format!("{} ", a.join(" "))])
        }
        Run::Action(name) => argv(&["action", name]),
    };
    Some(Routed::Command(vec![cmd], Dialect::Grofe))
}

/// The key a wheel step stands for.
fn wheel_key(kind: crate::server::input::MouseKind) -> Option<Key> {
    use crate::server::input::MouseKind::{WheelDown, WheelUp};
    let code = match kind {
        WheelUp => KeyCode::Up,
        WheelDown => KeyCode::Down,
        _ => return None,
    };
    Some(Key::new(code, Mods::default()))
}

/// Takes a client's keys while its palette is open.
pub struct PaletteHook;

impl InputHook for PaletteHook {
    fn on_input(
        &self,
        state: &mut State,
        client: ClientId,
        input: &Input,
        _now: Instant,
    ) -> Option<Routed> {
        if !state.palettes.is_open(client) {
            return None;
        }
        let Some(c) = state.clients.get(&client) else {
            state.palettes.open.remove(&client);
            return None;
        };
        let (session, size) = (c.session, c.size);
        let key = match input {
            Input::Key(key) => *key,
            Input::Mouse(m) => match wheel_key(m.kind) {
                Some(key) => key,
                None => return Some(Routed::Consumed),
            },
            Input::Paste { .. } => return Some(Routed::Consumed),
            Input::Focus(_) => return None,
        };
        if clients::key_settings(&state.model, session).is_prefix(&key) {
            return Some(Routed::Consumed);
        }
        let Palettes { open, recent, .. } = &mut state.palettes;
        let palette = open.get_mut(&client)?;
        let height = draw::list_height(size);
        let n = palette.shown(recent).len();
        palette.ui.clamp(n, height);
        let action = palette.ui.on_key(&key, n, true);
        let shown = palette.shown(recent);
        palette.ui.clamp(shown.len(), height);
        let row = shown
            .get(palette.ui.selected)
            .map(|&i| palette.rows[i].clone());
        match action {
            ListAction::Close | ListAction::Ctrl('g') => close(state, client),
            ListAction::Enter => return enter(state, client, session, row),
            _ => clients::mark_dirty(state, client),
        }
        Some(Routed::Consumed)
    }
}

/// Enter on `row`: the palette closes, the entry is remembered and runs.
fn enter(
    state: &mut State,
    client: ClientId,
    session: crate::types::SessionId,
    row: Option<Row>,
) -> Option<Routed> {
    let Some(row) = row else {
        return Some(Routed::Consumed);
    };
    close(state, client);
    state.palettes.note_run(&row.id);
    match &row.run {
        Run::Bound { table, key, .. } => keymenu::run_key(state, client, session, table, key),
        run => route_run(run),
    }
}
