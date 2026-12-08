//! Remote to local clipboard (spec 2026-12-07-remote-clipboard): a copy made
//! on the remote, by a program or in copy mode, reaches the outer terminal
//! of the local `grofe -r box` client as OSC 52, once, also after a
//! reconnect and through a nested grofe. The remote is this machine behind
//! a fake ssh, as in `tests/remote_forward_client.rs`.

mod common;
#[path = "acceptance/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::TestServer;
use harness::Harness;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tempfile::TempDir;

/// `hello`, base64.
const OSC_HELLO: &[u8] = b"\x1b]52;c;aGVsbG8=";

/// The remote side: a server, a remote `HOME`, the fake ssh, and the local
/// client's private dirs.
struct Remote {
    srv: TestServer,
    dir: TempDir,
}

impl Remote {
    fn new() -> Remote {
        let srv = TestServer::start();
        let dir = tempfile::Builder::new()
            .prefix("grofe-fw")
            .tempdir()
            .expect("tempdir");
        let root = dir.path();
        for d in [
            "home",
            "bin",
            "local-home",
            "local-config",
            "local-run",
            "files",
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_grofe"), root.join("bin/grofe")).unwrap();
        let script = format!(
            r#"#!/bin/sh
for a; do [ "$a" = -G ] && {{ echo "serveraliveinterval 0"; exit 0; }}; done
while [ $# -gt 0 ] && [ "$1" != -- ]; do shift; done
shift 2
[ -e '{root}/down' ] && {{ echo "ssh: connect to host box: Connection refused" >&2; exit 255; }}
case "$*" in *proxy*) echo $$ >> '{root}/proxies' ;; esac
export HOME='{root}/home' PATH='{root}/bin:/usr/bin:/bin' GROFE='{sock}'
export GROFE_NOTIFY_DESKTOP=off
export XDG_STATE_HOME='{state}' XDG_RUNTIME_DIR='{run}' XDG_CONFIG_HOME='{cfg}'
export SSH_AUTH_SOCK='{root}/agent.sock'
unset GROFE_PANE TMUX
# `exec` inside too: dash (Linux /bin/sh) forks for a -c command's last
# step where bash execs, and the test must signal the proxy itself.
exec /bin/sh -c "exec $*"
"#,
            root = root.display(),
            sock = srv.socket.display(),
            state = srv.state_home.display(),
            run = srv.runtime_dir.display(),
            cfg = srv.config_home.display(),
        );
        let ssh = root.join("ssh");
        crate::common::exec::write_script(&ssh, &script);
        Remote { srv, dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// A local `grofe -r box` with the fake ssh and private dirs.
    fn client(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_grofe"));
        cmd.env("GROFE_NOTIFY_DESKTOP", "off");
        cmd.args(["-r", "box"])
            .current_dir(self.root())
            .env_remove("GROFE")
            .env_remove("GROFE_PANE")
            .env_remove("TMUX")
            .env("GROFE_SSH", self.root().join("ssh"))
            .env("HOME", self.root().join("local-home"))
            .env("XDG_CONFIG_HOME", self.root().join("local-config"))
            .env("XDG_RUNTIME_DIR", self.root().join("local-run"))
            .env("TERM", "xterm-256color")
            .env_remove("COLORTERM");
        cmd
    }

    /// The pid of the latest proxy the fake ssh ran.
    fn proxy(&self) -> Pid {
        let pids = fs::read_to_string(self.root().join("proxies")).unwrap();
        Pid::from_raw(pids.lines().last().unwrap().trim().parse().unwrap())
    }

    /// An attached client with the remote prompt up.
    fn attach(&self) -> Harness {
        let mut h = Harness::spawn(self.client(), 100, 24);
        h.wait_for(common::PROMPT.trim());
        h
    }

    /// Runs `args` on the remote server.
    fn remote(&self, args: &[&str]) {
        self.srv.cmd(args).unwrap();
    }

    /// Types `printf` of an OSC 52 store of `hello` into the remote pane.
    fn osc52_hello(&self) {
        self.remote(&[
            "send-keys",
            "-t",
            "main",
            "printf '\\033]52;c;aGVsbG8=\\007'",
            "Enter",
        ]);
    }
}

fn count(h: &mut Harness, needle: &[u8]) -> usize {
    h.output()
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

#[test]
fn remote_osc52_reaches_client() {
    let r = Remote::new();
    r.remote(&["set", "-g", "set-clipboard", "on"]);
    let mut h = r.attach();
    r.osc52_hello();
    h.wait_for_output(OSC_HELLO, 0);
}

#[test]
fn remote_copy_mode_yank() {
    // Default `set-clipboard external`: copy-mode copies only.
    let r = Remote::new();
    let mut h = r.attach();
    r.remote(&["send-keys", "-t", "main", "echo YANKME", "Enter"]);
    h.wait_for("YANKME");
    r.remote(&["copy-mode", "-t", "main"]);
    for k in ["cursor-up", "select-line", "copy-selection-and-cancel"] {
        r.remote(&["send-keys", "-X", "-t", "main", k]);
    }
    // tmux sends an empty selection parameter; the text is the line and its newline.
    h.wait_for_output(b"\x1b]52;;WUFOS01FCg==", 0);
}

#[test]
fn a_program_copy_is_ignored_unless_set_clipboard_is_on() {
    let r = Remote::new();
    let mut h = r.attach();
    r.osc52_hello();
    r.remote(&["send-keys", "-t", "main", "echo done-marker", "Enter"]);
    h.wait_for("done-marker");
    assert_eq!(count(&mut h, OSC_HELLO), 0);
}

#[test]
fn copies_arrive_after_a_reconnect() {
    let r = Remote::new();
    r.remote(&["set", "-g", "set-clipboard", "on"]);
    let mut h = r.attach();
    fs::write(r.root().join("down"), "").unwrap();
    kill(r.proxy(), Signal::SIGKILL).unwrap();
    h.wait_for("reconnecting to box");
    fs::remove_file(r.root().join("down")).unwrap();
    h.wait_until("the reconnect", Duration::from_secs(20), |t| {
        !t.contains("reconnecting to box")
    });
    r.osc52_hello();
    h.wait_for_output(OSC_HELLO, 0);
}

#[test]
fn nested_grofe_delivers_one_copy() {
    let r = Remote::new();
    r.remote(&["set", "-g", "set-clipboard", "on"]);
    let local = TestServer::start();
    local.cmd(&["new-session", "-d", "-s", "main"]).unwrap();
    local.cmd(&["set", "-g", "set-clipboard", "on"]).unwrap();
    let mut h = Harness::spawn_attach_with_env(local.command(), "main", &[], 100, 24);
    h.wait_for(common::PROMPT.trim());
    let q = |p: &Path| format!("'{}'", p.display());
    let root = r.root();
    local
        .cmd(&[
            "send-keys",
            "-t",
            "main",
            &format!(
                "env -u GROFE -u GROFE_PANE -u TMUX -u COLORTERM GROFE_SSH={} HOME={} XDG_CONFIG_HOME={} TERM=xterm-256color {} -r box",
                q(&root.join("ssh")),
                q(&root.join("local-home")),
                q(&root.join("local-config")),
                q(Path::new(env!("CARGO_BIN_EXE_grofe"))),
            ),
            "Enter",
        ])
        .unwrap();
    // The inner client takes the pane's screen, so the typed line goes.
    // The inner client takes the pane's screen, so the typed line goes.
    h.wait_until("the inner client", Duration::from_secs(20), |t| {
        !t.contains("-r box")
    });
    r.srv
        .wait_for(
            || {
                r.srv
                    .cmd(&["list-clients"])
                    .is_ok_and(|c| !c.trim().is_empty())
            },
            Duration::from_secs(20),
        )
        .unwrap();
    r.osc52_hello();
    let at = h.wait_for_output(OSC_HELLO, 0);
    r.remote(&["send-keys", "-t", "main", "echo done-marker", "Enter"]);
    h.wait_until("the marker", Duration::from_secs(10), |t| {
        t.contains("done-marker")
    });
    assert_eq!(count(&mut h, OSC_HELLO), 1, "one copy, after byte {at}");
}
