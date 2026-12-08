//! The command palette (`prefix C-Space`) against a real server: keys typed
//! into an attached client's pty on a private `-S` socket.

mod common;
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "acceptance/harness.rs"]
mod harness;

use std::fs;
use std::time::Duration;

use common::{TestServer, try_wait_until};
use harness::Harness;

const WAIT: Duration = Duration::from_secs(10);
const PREFIX: &str = "\x02";
/// `C-Space` reaches a program as a NUL byte.
const C_SPACE: &str = "\x00";

fn ok(srv: &TestServer, args: &[&str]) -> String {
    srv.cmd(args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
}

/// A server whose config dir holds `init`, session `main` with two panes.
fn with_init(init: &str) -> TestServer {
    let srv = TestServer::builder().unstarted();
    let dir = srv.config_home.join("grofe");
    fs::create_dir_all(&dir).expect("mkdir config");
    fs::write(dir.join("init.luau"), init).expect("write init.luau");
    ok(&srv, &["start-server"]);
    let new = [
        "new-session",
        "-d",
        "-s",
        "main",
        "-x",
        "100",
        "-y",
        "30",
        "cat",
    ];
    ok(&srv, &new);
    ok(&srv, &["split-window", "-t", "main", "cat"]);
    srv
}

fn attach(srv: &TestServer) -> Harness {
    let mut a = Harness::spawn_attach_with_env(srv.command(), "main", &[], 100, 30);
    a.wait_for_output(b"\x1b[2J", 0);
    a
}

fn zoomed(srv: &TestServer) -> bool {
    ok(
        srv,
        &[
            "display-message",
            "-p",
            "-t",
            "main",
            "#{window_zoomed_flag}",
        ],
    )
    .trim()
        == "1"
}

fn opt(srv: &TestServer, name: &str) -> String {
    ok(srv, &["display-message", "-p", &format!("#{{{name}}}")])
        .trim()
        .to_string()
}

fn open_palette(a: &mut Harness) {
    a.send(PREFIX);
    a.send(C_SPACE);
    a.wait_for("Command palette");
}

const MARK_ACTION: &str = "grofe.action{ name = 'mark', title = 'Mark it done', run = function() \
     grofe.cmd{'set-option', '-g', '@ran', 'yes'} end }\n";

#[test]
fn palette_opens_and_runs() {
    let srv = with_init("");
    let mut a = attach(&srv);
    assert!(!zoomed(&srv));
    open_palette(&mut a);
    a.send("zoom");
    a.wait_for("prefix z");
    a.send("\r");
    try_wait_until(|| zoomed(&srv), WAIT).unwrap_or_else(|e| panic!("{e}: zoomed"));
    a.wait_until("palette closed", WAIT, |t| !t.contains("Command palette"));
}

#[test]
fn palette_esc_runs_nothing() {
    let srv = with_init("");
    let mut a = attach(&srv);
    open_palette(&mut a);
    a.send("zoom");
    a.wait_for("prefix z");
    a.send("\x1b");
    a.wait_until("palette closed", WAIT, |t| !t.contains("Command palette"));
    assert!(!zoomed(&srv));
}

#[test]
fn palette_opens_from_the_key_menu() {
    let srv = with_init("");
    let mut a = attach(&srv);
    a.send(PREFIX);
    a.send(" ");
    a.wait_for("C-Space palette");
    a.send(C_SPACE);
    a.wait_for("Command palette");
    a.wait_until("menu closed", WAIT, |t| !t.contains("Keys · prefix"));
}

#[test]
fn lua_action_in_palette() {
    let srv = with_init(MARK_ACTION);
    let mut a = attach(&srv);
    open_palette(&mut a);
    a.send("mark it");
    a.wait_for("action");
    a.send("\r");
    try_wait_until(|| opt(&srv, "@ran") == "yes", WAIT)
        .unwrap_or_else(|e| panic!("{e}: @ran; log:\n{}", srv.log()));
}

#[test]
fn lua_action_bind() {
    let init = format!("{MARK_ACTION}grofe.cmd{{'bind-key', 'D', 'action', 'mark'}}\n");
    let srv = with_init(&init);
    let mut a = attach(&srv);
    a.send(PREFIX);
    a.send("D");
    try_wait_until(|| opt(&srv, "@ran") == "yes", WAIT)
        .unwrap_or_else(|e| panic!("{e}: @ran; log:\n{}", srv.log()));
}

#[test]
fn lua_action_error_message() {
    let init =
        "grofe.action{ name = 'bad', title = 'Break it', run = function() error('kaboom') end }\n";
    let srv = with_init(init);
    let mut a = attach(&srv);
    open_palette(&mut a);
    a.send("break it");
    a.wait_for("action");
    a.send("\r");
    try_wait_until(|| ok(&srv, &["show-messages"]).contains("kaboom"), WAIT)
        .unwrap_or_else(|e| panic!("{e}: message; log:\n{}", srv.log()));
    a.wait_until("palette closed", WAIT, |t| !t.contains("Command palette"));
}

#[test]
fn command_with_arguments_opens_the_prompt() {
    let srv = with_init("");
    let mut a = attach(&srv);
    open_palette(&mut a);
    a.send("rename-window");
    a.wait_for("cmd");
    a.send("\r");
    a.wait_for(":rename-window");
}

#[test]
fn palette_limited_to_one_table() {
    let srv = with_init("");
    let mut a = attach(&srv);
    ok(&srv, &["command-palette", "-T", "root"]);
    a.wait_for("Command palette");
    a.send("kill-server");
    // The root table binds nothing like it, and commands are not listed.
    a.wait_for("no match");
}

#[test]
fn a_second_action_of_the_same_name_replaces_the_first() {
    let init = "grofe.action{ name = 'x', title = 'First', run = function() end }\n\
                grofe.action{ name = 'x', title = 'Second', run = function() end }\n";
    let srv = with_init(init);
    try_wait_until(
        || ok(&srv, &["show-messages"]).contains("action x replaced"),
        WAIT,
    )
    .unwrap_or_else(|e| panic!("{e}: message; log:\n{}", srv.log()));
    let mut a = attach(&srv);
    open_palette(&mut a);
    a.send("second");
    a.wait_until("only the second", WAIT, |t| {
        t.contains("Second") && !t.contains("First")
    });
}
