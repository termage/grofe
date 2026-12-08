//! OSC 7577 program resume (spec 2026-12-07): a pane's program reports how
//! to resume it, a `[resume]` rule decides whether grofe runs that after a
//! restart, and nothing else ever does.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{TestServer, wait_prompt};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(15);
const TRUST_SLEEP: &str = "[resume.trust.sleep]\ncommand = [\"sleep\"]\n";

/// `report.sh MODE`: reports `sleep 300` in the current directory with this
/// pane's token, then by MODE becomes `sleep 300` (`report`), clears the
/// record a second later and becomes it (`clear`), or exits after two
/// seconds (`exit`).
const REPORT: &str = r#"#!/bin/sh
b() { printf %s "$1" | base64 | tr -d '\n'; }
send() {
  head="pid=$$:time=$(date +%s):$1"
  mac=$(printf %s "$head:$OSC7577_TOKEN" | (shasum -a 256 2>/dev/null || sha256sum) | cut -d' ' -f1)
  printf '\033]7577;%s:mac=%s\033\\' "$head" "$mac"
}
send "argv=$(b sleep),$(b 300):cwd=$(b "$PWD")"
case "$1" in
clear) sleep 1; send "clear=1" ;;
exit) sleep 2; exit 0 ;;
esac
exec sleep 300
"#;

struct Fixture {
    dir: TempDir,
    script: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("report.sh");
        common::exec::write_script(&script, REPORT);
        fs::create_dir(dir.path().join("work")).expect("work dir");
        Fixture { dir, script }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work").canonicalize().expect("work")
    }

    /// A started server reading `config`, with a session `main`.
    fn server(&self, config: &str) -> TestServer {
        let srv = TestServer::builder()
            .restore_on_start(true)
            .path_env("/usr/bin:/bin")
            .start();
        let dir = srv.config_home.join("grofe");
        fs::create_dir_all(&dir).expect("config dir");
        fs::write(dir.join("config.toml"), config).expect("config");
        let srv = srv.restart();
        ok(&srv, &["new-session", "-d", "-s", "main"]);
        wait_prompt(&srv, "main:1.1");
        srv
    }

    /// Runs `report.sh mode` in the work directory of `target`.
    fn run(&self, srv: &TestServer, target: &str, mode: &str) {
        let line = format!(
            "cd {} && {} {mode}",
            self.work().display(),
            self.script.display()
        );
        ok(srv, &["send-keys", "-t", target, "-l", &line]);
        ok(srv, &["send-keys", "-t", target, "Enter"]);
    }
}

fn ok(srv: &TestServer, args: &[&str]) -> String {
    srv.cmd(args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
}

fn resume(srv: &TestServer) -> String {
    ok(
        srv,
        &["display-message", "-p", "-t", "main:1.1", "#{pane_resume}"],
    )
    .trim_end()
    .to_string()
}

fn saved(srv: &TestServer) -> String {
    fs::read_to_string(srv.snapshot_path()).unwrap_or_default()
}

fn after_crash(srv: TestServer) -> TestServer {
    srv.kill_hard();
    srv.restart()
}

#[test]
fn resume_7577_restore() {
    let fx = Fixture::new();
    let srv = fx.server(TRUST_SLEEP);
    fx.run(&srv, "main:1.1", "report");
    srv.wait_for(|| resume(&srv).ends_with("sleep 300"), WAIT)
        .expect("the report is stored");
    srv.wait_for(|| saved(&srv).contains("\"300\""), WAIT)
        .expect("saved");
    let srv = after_crash(srv);
    srv.wait_for(|| resume(&srv).ends_with("sleep 300"), WAIT)
        .expect("resumed");
    let cmd = || {
        ok(
            &srv,
            &[
                "display-message",
                "-p",
                "-t",
                "main:1.1",
                "#{pane_current_command}",
            ],
        )
    };
    srv.wait_for(|| cmd().trim() == "sleep", WAIT)
        .expect("sleep runs");
    let path = ok(
        &srv,
        &[
            "display-message",
            "-p",
            "-t",
            "main:1.1",
            "#{pane_current_path}",
        ],
    );
    assert_eq!(Path::new(path.trim()), fx.work());
}

#[test]
fn resume_refused_no_rule() {
    let fx = Fixture::new();
    let srv = fx.server("");
    fx.run(&srv, "main:1.1", "report");
    let explain = || {
        srv.cmd(&["agent", "explain", "main:1.1"])
            .unwrap_or_default()
    };
    srv.wait_for(|| explain().contains("refused: no rule"), WAIT)
        .expect("explained");
    assert_eq!(resume(&srv), "");
    let work = fx.work().display().to_string();
    srv.wait_for(|| saved(&srv).contains(&work), WAIT)
        .expect("the pane is saved");
    assert!(!saved(&srv).contains("\"300\""));
    let srv = after_crash(srv);
    wait_prompt(&srv, "main:1.1");
    assert_eq!(resume(&srv), "");
}

#[test]
fn resume_token_per_pane() {
    let fx = Fixture::new();
    let srv = fx.server("");
    ok(&srv, &["split-window", "-h", "-t", "main:1"]);
    let out = fx.dir.path().join("tokens");
    for (i, target) in ["main:1.1", "main:1.2"].iter().enumerate() {
        wait_prompt(&srv, target);
        let line = format!("echo $OSC7577_TOKEN > {}.{i}", out.display());
        ok(&srv, &["send-keys", "-t", target, "-l", &line]);
        ok(&srv, &["send-keys", "-t", target, "Enter"]);
    }
    let read = |i: usize| fs::read_to_string(format!("{}.{i}", out.display())).unwrap_or_default();
    srv.wait_for(
        || read(0).trim().len() == 32 && read(1).trim().len() == 32,
        WAIT,
    )
    .expect("tokens");
    assert_ne!(read(0), read(1));
}

#[test]
fn resume_clear() {
    let fx = Fixture::new();
    let srv = fx.server(TRUST_SLEEP);
    fx.run(&srv, "main:1.1", "clear");
    srv.wait_for(|| resume(&srv).ends_with("sleep 300"), WAIT)
        .expect("stored");
    srv.wait_for(|| resume(&srv).is_empty(), WAIT)
        .expect("cleared");
}

#[test]
fn resume_pid_exit_drops() {
    let fx = Fixture::new();
    let srv = fx.server(TRUST_SLEEP);
    fx.run(&srv, "main:1.1", "exit");
    srv.wait_for(|| resume(&srv).ends_with("sleep 300"), WAIT)
        .expect("stored");
    srv.wait_for(|| resume(&srv).is_empty(), WAIT)
        .expect("dropped with its pid");
    srv.wait_for(|| !saved(&srv).contains("\"300\""), WAIT)
        .expect("not saved");
}
