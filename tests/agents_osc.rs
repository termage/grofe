//! Program Status Protocol 0.4 (OSC 7501), as a pane's program speaks it:
//! child records under the pane's root, their drop on a new prompt or the
//! foreground process's exit, the record cap, attention and the tmux wrapper.
//! Docs: docs/specs/2026-12-07-program-status.md.

mod common;

use std::time::Duration;

use common::{PROMPT, TestServer};

const WAIT: Duration = Duration::from_secs(10);

struct Fx {
    srv: TestServer,
}

impl Fx {
    fn new() -> Fx {
        let srv = TestServer::start();
        srv.cmd(&["new-session", "-d", "-s", "main", "-x", "120", "-y", "30"])
            .expect("new-session");
        let f = Fx { srv };
        f.srv
            .wait_for(
                || {
                    (f.srv.capture("main").lines())
                        .any(|l| l.trim_end().ends_with(PROMPT.trim_end()))
                },
                WAIT,
            )
            .expect("shell prompt");
        f
    }

    fn type_line(&self, line: &str) {
        self.type_in("main", line);
    }

    fn type_in(&self, target: &str, line: &str) {
        for keys in [&["-l", line][..], &["Enter"][..]] {
            let mut argv = vec!["send-keys", "-t", target];
            argv.extend(keys);
            self.srv.cmd(&argv).expect("send-keys");
        }
    }

    /// The shell prints each body as one OSC 7501 report.
    fn report(&self, bodies: &[&str]) {
        self.report_in("main", bodies);
    }

    fn report_in(&self, target: &str, bodies: &[&str]) {
        let args: Vec<String> = bodies.iter().map(|b| format!("'{b}'")).collect();
        self.type_in(
            target,
            &format!(
                "for b in {}; do printf '\\033]7501;%s\\033\\\\' \"$b\"; done",
                args.join(" ")
            ),
        );
    }

    /// One line per record, `format` expanded for each.
    fn records(&self, format: &str) -> Vec<String> {
        let out = self.srv.cmd(&["agent", "list", "-F", format]);
        out.unwrap_or_default().lines().map(String::from).collect()
    }

    fn wait_records(&self, format: &str, want: &[&str]) {
        self.srv
            .wait_for(|| self.records(format) == want, WAIT)
            .unwrap_or_else(|e| panic!("{e}: wanted {want:?}, got {:?}", self.records(format)));
    }

    /// Waits until everything printed so far is applied: the root's title
    /// becomes a marker the pane prints last.
    fn settle(&self) {
        self.report(&[&format!("state=idle:title={}", b64("settled"))]);
        self.srv
            .wait_for(
                || {
                    self.records("#{agent_title}")
                        .first()
                        .is_some_and(|t| t == "settled")
                },
                WAIT,
            )
            .expect("settled");
    }
}

fn b64(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text)
}

#[test]
fn status_child_records() {
    let f = Fx::new();
    let title = format!(
        "state=working:id=build/test:progress=42:title={}",
        b64("Tests")
    );
    f.report(&[
        "state=working:id=build",
        &title,
        "state=blocked:kind=auth:id=lint",
    ]);
    f.wait_records("#{agent_id}", &["", "build", "build/test", "lint"]);
    f.wait_records(
        "#{agent_state}|#{agent_progress}|#{agent_title}",
        &["idle||", "working||", "working|42|Tests", "blocked||"],
    );
}

#[test]
fn status_clear_removes_children() {
    let f = Fx::new();
    f.report(&[
        "state=working:id=a",
        "state=working:id=a/b",
        "state=idle:id=ab",
    ]);
    f.wait_records("#{agent_id}", &["", "a", "a/b", "ab"]);
    f.report(&["state=clear:id=a"]);
    f.wait_records("#{agent_id}", &["", "ab"]);
}

#[test]
fn status_drop_on_prompt() {
    let f = Fx::new();
    f.report(&[
        "state=working:id=run",
        "state=done:id=ok",
        "state=blocked:id=ask",
    ]);
    f.wait_records("#{agent_id}", &["", "ask", "ok", "run"]);
    f.type_line(r"printf '\033]133;A\033\\'");
    f.wait_records("#{agent_id}:#{agent_state}", &[":idle", "ok:done"]);
}

#[test]
fn status_drop_on_exit() {
    let f = Fx::new();
    f.report(&["state=done:id=keep"]);
    f.wait_records("#{agent_id}", &["", "keep"]);
    f.type_line(r#"sh -c 'printf "\033]7501;state=working:id=job\033\\\\"; sleep 1; exit 0'"#);
    f.wait_records("#{agent_id}", &["", "job", "keep"]);
    // The running record ends with its process; the done one never does.
    f.wait_records("#{agent_id}:#{agent_state}", &[":idle", "keep:done"]);
}

#[test]
fn status_record_cap() {
    let f = Fx::new();
    f.type_line(
        r"i=0; while [ $i -lt 257 ]; do printf '\033]7501;state=idle:id=c%d\033\\' $i; i=$((i+1)); done",
    );
    f.srv
        .wait_for(|| f.records("#{agent_id}").len() >= 256, WAIT)
        .expect("records");
    f.settle();
    assert_eq!(f.records("#{agent_id}").len(), 256);
}

#[test]
fn status_attention_order() {
    let f = Fx::new();
    f.report(&["state=working", "state=blocked:id=ask"]);
    f.wait_records("#{agent_attention}", &["1", "1"]);
    f.wait_records("#{agent_state}", &["working", "blocked"]);
    f.wait_records("#{window_agent_state}", &["blocked", "blocked"]);
    let out = f.srv.cmd(&["agent", "next"]).expect("agent next");
    assert!(!out.contains("no agent needs you"), "{out}");
    f.report(&["state=clear:id=ask"]);
    f.wait_records("#{agent_attention}", &["0"]);
}

#[test]
fn status_tmux_wrapped() {
    let f = Fx::new();
    f.type_line(r"printf '\033Ptmux;\033\033]7501;state=working:id=w\033\033\\\033\\'");
    f.wait_records("#{agent_id}:#{agent_state}", &[":idle", "w:working"]);
}

#[test]
fn status_same_id_in_two_panes_stays_separate() {
    let f = Fx::new();
    let other = f
        .srv
        .cmd(&["new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main"])
        .expect("new-window")
        .trim()
        .to_string();
    f.report(&["state=working:id=same"]);
    f.report_in(&other, &["state=done:id=same"]);
    let want = |pane: &str, state: &str| format!("{pane} same {state}");
    let first = f
        .srv
        .cmd(&["display-message", "-p", "-t", "main", "#{pane_id}"]);
    let first = first.expect("pane").trim().to_string();
    f.srv
        .wait_for(
            || {
                let got = f.records("#{pane_id} #{agent_id} #{agent_state}");
                got.contains(&want(&first, "working")) && got.contains(&want(&other, "done"))
            },
            WAIT,
        )
        .unwrap_or_else(|e| {
            panic!(
                "{e}: {:?}",
                f.records("#{pane_id} #{agent_id} #{agent_state}")
            )
        });
}

/// `OSC 7501 ; ? ST` from a pane is answered on its input with the states
/// and kinds the protocol lists.
#[test]
fn status_query_is_answered() {
    let f = Fx::new();
    let out = f.srv.home.join("query-reply");
    let want = "\x1b]7501;?:states=idle,working,done,blocked,error,clear:kinds=permission,question,auth\x1b\\";
    f.type_line(&format!(
        r#"sh -c 'stty raw -echo; printf "\033]7501;?\033\\\\"; head -c {} > {}'"#,
        want.len(),
        out.display()
    ));
    let read = || std::fs::read_to_string(&out).unwrap_or_default();
    f.srv
        .wait_for(|| read().len() >= want.len(), WAIT)
        .unwrap_or_else(|e| panic!("{e}: {:?}", read()));
    assert_eq!(read(), want);
}

const JOB: &str = r#"sh -c 'printf "\033]7501;state=working:id=job\033\\\\"; sleep 1; exit 0'"#;

/// A root a hook or CLI made is no reason to keep what OSC 7501 reported
/// running after its process is gone.
#[test]
fn status_child_of_a_cli_root_ends_with_its_process() {
    let f = Fx::new();
    let cli = format!(
        "{} -S {} agent report idle --kind claude",
        env!("CARGO_BIN_EXE_grofe"),
        f.srv.socket.display()
    );
    f.type_line(&cli);
    f.wait_records("#{agent_state}", &["idle"]);
    f.type_line(JOB);
    f.wait_records("#{agent_id}", &["", "job"]);
    f.wait_records("#{agent_id}", &[""]);
}

/// The sweep timer stops when nothing runs; a running child restarts it.
#[test]
fn status_running_child_restarts_a_stopped_sweep() {
    let f = Fx::new();
    f.report(&["state=idle"]);
    f.wait_records("#{agent_state}", &["idle"]);
    std::thread::sleep(Duration::from_millis(2500));
    f.type_line(JOB);
    f.wait_records("#{agent_id}", &["", "job"]);
    f.wait_records("#{agent_id}", &[""]);
}
