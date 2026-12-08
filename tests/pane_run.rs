//! `grofe pane run` and `pane wait`, and the skill `agent setup --skill`.
mod common;

use common::{CmdOutput, TestServer};

fn code(out: &CmdOutput) -> i32 {
    out.status.code().unwrap_or(-1)
}

fn server() -> TestServer {
    let srv = TestServer::start();
    srv.cmd(&["new-session", "-d", "-s", "main", "-x", "80", "-y", "40"])
        .expect("new-session");
    srv
}

#[test]
fn exit_status_through_wait_and_run_wait() {
    let srv = server();
    let id = srv.run(&["pane", "run", "--label", "t", "--", "sh", "-c", "exit 7"]);
    assert_eq!(code(&id), 0, "{id:?}");
    assert!(id.stdout.trim().starts_with('%'), "{id:?}");
    assert_eq!(code(&srv.run(&["pane", "wait", "t"])), 7);
    // The child's 3 is also grofe's "not found" code.
    let out = srv.run(&["pane", "run", "--wait", "--", "sh", "-c", "exit 3"]);
    assert_eq!(code(&out), 3, "{out:?}");
}

#[test]
fn split_below_takes_the_ratio() {
    let srv = server();
    let out = srv.run(&[
        "pane", "run", "--split", "below", "--ratio", "30", "-t", "main:", "--", "sleep", "30",
    ]);
    assert_eq!(code(&out), 0, "{out:?}");
    let h: i32 = srv
        .cmd(&[
            "display-message",
            "-p",
            "-t",
            out.stdout.trim(),
            "#{pane_height}",
        ])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        (11..=13).contains(&h),
        "30% of 40 rows is about 12, got {h}"
    );
}

#[test]
fn wait_timeout_leaves_the_pane_running() {
    let srv = server();
    let id = srv
        .run(&["pane", "run", "--label", "slow", "--", "sleep", "30"])
        .stdout;
    let out = srv.run(&["pane", "wait", "slow", "--for", "1s"]);
    assert_eq!(code(&out), 1, "{out:?}");
    let dead = srv.cmd(&["display-message", "-p", "-t", id.trim(), "#{pane_dead}"]);
    assert_eq!(dead.map(|d| d.trim().to_string()), Ok("0".into()));
}

#[test]
fn killed_by_signal_is_128_plus_n() {
    let srv = server();
    srv.run(&[
        "pane",
        "run",
        "--label",
        "k",
        "--",
        "sh",
        "-c",
        "kill -TERM $$; sleep 5",
    ]);
    assert_eq!(code(&srv.run(&["pane", "wait", "k", "--for", "20s"])), 143);
}

#[test]
fn labels_missing_ambiguous_taken_and_bad() {
    let srv = server();
    assert_eq!(code(&srv.run(&["pane", "wait", "nope"])), 3);
    let first = srv.run(&["pane", "run", "--label", "a", "--", "sleep", "30"]);
    assert_eq!(code(&first), 0, "{first:?}");
    let taken = srv.run(&["pane", "run", "--label", "a", "--", "true"]);
    assert_eq!(code(&taken), 3, "{taken:?}");
    // A second pane with the label, set by hand, makes it ambiguous.
    let id = srv
        .cmd(&["split-window", "-d", "-P", "-F", "#{pane_id}"])
        .unwrap();
    srv.cmd(&["set-option", "-p", "-t", id.trim(), "@label", "a"])
        .unwrap();
    let amb = srv.run(&["pane", "wait", "a"]);
    assert_eq!(code(&amb), 3, "{amb:?}");
    assert!(amb.stderr.contains("ambiguous label"), "{amb:?}");
    for bad in [
        &["pane", "run", "--bogus", "--", "true"][..],
        &["pane", "run", "--label", "a b", "--", "true"],
        &["pane", "run", "--label", "%x", "--", "true"],
        &["pane", "run", "--label", "z"],
    ] {
        assert_eq!(code(&srv.run(bad)), 2, "{bad:?}");
    }
}

#[test]
fn server_unreachable_is_4() {
    let srv = TestServer::unstarted();
    assert_eq!(code(&srv.run(&["pane", "wait", "t"])), 4);
}

fn setup_skill(srv: &TestServer, kind: &str) -> CmdOutput {
    srv.run(&["agent", "setup", "--skill", kind])
}

#[test]
fn skill_install_owned_and_user_file() {
    let srv = TestServer::unstarted();
    let path = srv.home.join(".claude/skills/grofe/SKILL.md");
    assert_eq!(code(&setup_skill(&srv, "claude")), 0);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("grofe-managed"));
    assert_eq!(
        code(&setup_skill(&srv, "claude")),
        0,
        "an owned file updates"
    );
    let status = srv.run(&["agent", "setup", "--status"]).stdout;
    assert!(status.contains("claude skill: installed"), "{status}");
    std::fs::write(&path, "mine\n").unwrap();
    let out = setup_skill(&srv, "claude");
    assert!(out.stdout.contains("left alone"), "{out:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
    let status = srv.run(&["agent", "setup", "--status"]).stdout;
    assert!(status.contains("claude skill: user-owned"), "{status}");
}
