//! The palette's rows: where they come from, which are hidden as
//! duplicates, and the order a filter shows them in.

use std::collections::HashSet;

use crate::server::input::Key;
use crate::server::keymenu;
use crate::server::listview;

/// How many recently run entries lead the unfiltered list.
pub(super) const RECENT: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Key,
    Action,
    Cmd,
}

impl Source {
    pub(super) fn tag(self) -> &'static str {
        match self {
            Source::Key => "key",
            Source::Action => "action",
            Source::Cmd => "cmd",
        }
    }
}

/// What Enter does on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Run {
    Bound {
        table: String,
        key: Key,
        /// The binding's commands, joined with `; `.
        cmd: String,
    },
    Command {
        argv: Vec<String>,
        needs_args: bool,
    },
    Action(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    /// Names the entry across openings, for the recent list.
    pub id: String,
    pub source: Source,
    pub title: String,
    /// `prefix z` for a binding.
    pub key: Option<String>,
    pub run: Run,
    /// Dim text after the title: a binding's command, a command's
    /// description or, with none, its usage.
    pub detail: String,
    /// Whether the filter matches `detail` too; a command's usage is not
    /// searched.
    pub indexed: bool,
}

impl Row {
    /// What the filter matches: the title first, so the match positions
    /// of the drawn title stay put.
    pub(super) fn haystack(&self) -> String {
        if self.indexed {
            format!("{} {}", self.title, self.detail)
        } else {
            self.title.clone()
        }
    }
}

/// A grofe command as the table lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommandInfo {
    pub argv: Vec<String>,
    pub usage: String,
    /// What the verb does, from its default binding.
    pub desc: Option<String>,
    pub needs_args: bool,
}

/// A Lua action as `grofe.action` registered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub name: String,
    pub title: String,
    pub id: u32,
    pub args: Vec<String>,
}

/// The key a binding row shows: the root table's keys bare, the others
/// after their table (`prefix z`).
fn key_label(table: &str, key: &Key) -> String {
    match table {
        "root" => key.to_string(),
        _ => format!("{table} {key}"),
    }
}

pub(super) fn binding_rows(table: &str, rows: Vec<keymenu::Row>) -> Vec<Row> {
    rows.into_iter()
        .map(|r| Row {
            id: format!("key:{table}:{}", r.key),
            source: Source::Key,
            title: r.label,
            key: Some(key_label(table, &r.key)),
            detail: if r.described {
                r.cmd.clone()
            } else {
                String::new()
            },
            indexed: true,
            run: Run::Bound {
                table: table.to_string(),
                key: r.key,
                cmd: r.cmd,
            },
        })
        .collect()
}

pub(super) fn action_rows(actions: &[Action]) -> Vec<Row> {
    actions
        .iter()
        .map(|a| Row {
            id: format!("action:{}", a.name),
            source: Source::Action,
            title: a.title.clone(),
            key: None,
            run: Run::Action(a.name.clone()),
            detail: String::new(),
            indexed: true,
        })
        .collect()
}

pub(super) fn command_rows(commands: Vec<CommandInfo>) -> Vec<Row> {
    commands
        .into_iter()
        .map(|c| {
            let title = c.argv.join(" ");
            Row {
                id: format!("cmd:{title}"),
                source: Source::Cmd,
                title,
                key: None,
                run: Run::Command {
                    argv: c.argv,
                    needs_args: c.needs_args,
                },
                indexed: c.desc.is_some(),
                detail: c.desc.unwrap_or(c.usage),
            }
        })
        .collect()
}

/// Bindings, then actions, then commands; a command row that runs exactly
/// what a binding runs is left out, the binding shows it.
pub(super) fn assemble(bindings: Vec<Row>, actions: Vec<Row>, commands: Vec<Row>) -> Vec<Row> {
    let bound: HashSet<&str> = bindings
        .iter()
        .filter_map(|r| match &r.run {
            Run::Bound { cmd, .. } => Some(cmd.as_str()),
            _ => None,
        })
        .collect();
    let commands: Vec<Row> = commands
        .into_iter()
        .filter(|r| !matches!(&r.run, Run::Command { argv, .. } if bound.contains(argv.join(" ").as_str())))
        .collect();
    bindings
        .into_iter()
        .chain(actions)
        .chain(commands)
        .collect()
}

/// Positions in `rows` to show for `query`: the best matches first, ties
/// in row order. With no query, the `recent` ids lead, newest first.
pub(super) fn shown(rows: &[Row], texts: &[String], query: &str, recent: &[String]) -> Vec<usize> {
    let mut order = listview::filter(texts, query);
    if query.is_empty() {
        let lead: Vec<usize> = recent
            .iter()
            .filter_map(|id| rows.iter().position(|r| &r.id == id))
            .collect();
        order.retain(|i| !lead.contains(i));
        order.splice(0..0, lead);
    }
    order
}
