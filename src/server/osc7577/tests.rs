use super::*;
use crate::config::{ConfigError, ConfigTrust, Env, Resolved};

const TOKEN: &str = "dummy-token-replace-me";
const NOW: u64 = 1_795_543_200;

fn report(head: &str) -> Vec<u8> {
    format!("{head}:mac={}", mac_of(head, TOKEN)).into_bytes()
}

fn judged(head: &str) -> Outcome {
    judge(TOKEN, &report(head), NOW, &mut HashSet::new())
}

fn b64(s: &str) -> String {
    STANDARD.encode(s)
}

fn words(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn mac_valid() {
    let head = "pid=74877:time=1795543200:clear=1";
    assert_eq!(mac_of(head, TOKEN).len(), 64);
    assert_eq!(judged(head), Outcome::Clear(74877));
}

#[test]
fn mac_wrong_token() {
    let body = report("pid=1:time=1795543200:clear=1");
    let out = judge("other", &body, NOW, &mut HashSet::new());
    assert_eq!(out, Outcome::Ignored("bad mac"));
}

#[test]
fn time_skew() {
    assert_eq!(
        judged(&format!("pid=1:time={}:clear=1", NOW + 59)),
        Outcome::Clear(1)
    );
    let late = judged(&format!("pid=1:time={}:clear=1", NOW + 61));
    assert_eq!(late, Outcome::Ignored("bad time"));
}

#[test]
fn replay_same_pid_time() {
    let body = report("pid=1:time=1795543200:clear=1");
    let mut seen = HashSet::new();
    assert_eq!(judge(TOKEN, &body, NOW, &mut seen), Outcome::Clear(1));
    assert_eq!(
        judge(TOKEN, &body, NOW, &mut seen),
        Outcome::Ignored("replay")
    );
}

#[test]
fn grammar_rejects() {
    let t = "pid=5:time=1795543200";
    let a = b64("nvim");
    for tail in [
        format!("argv={}", b64("./run.sh")),
        "argv=".to_string(),
        format!("argv={a}:clear=1"),
        format!("argv={a}:need=future"),
        format!("argv={a}:cwd={}", b64("rel")),
        "argv=!!".to_string(),
        "x=1".to_string(),
        // One element runs through `$SHELL -c`: never anything but a plain word.
        format!("argv={}", b64("/bin/true;curl x|sh;/nvim")),
        format!("argv={}", b64("$(id)")),
    ] {
        assert_eq!(judged(&format!("{t}:{tail}")), Outcome::Reject(5), "{tail}");
    }
    // `mac` not last: the mac no longer covers the body.
    let bad = format!("pid=5:time={NOW}:mac={}:argv={a}", mac_of("x", TOKEN));
    let out = judge(TOKEN, bad.as_bytes(), NOW, &mut HashSet::new());
    assert_eq!(out, Outcome::Ignored("bad mac"));
}

#[test]
fn argv_decode() {
    let out = judged("pid=7:time=1795543200:argv=bnZpbQ==,LVM=");
    assert_eq!(
        out,
        Outcome::Report {
            pid: 7,
            argv: words(&["nvim", "-S"]),
            cwd: None
        }
    );
    let odd = format!(
        "pid=7:time=1795543201:argv={},{}:cwd={}",
        b64("/bin/echo"),
        b64("Grüße\n"),
        b64("/tmp")
    );
    let Outcome::Report { argv, cwd, .. } = judged(&odd) else {
        panic!("not a report");
    };
    assert_eq!(argv, words(&["/bin/echo", "Grüße\n"]));
    assert_eq!(cwd, Some(PathBuf::from("/tmp")));
}

fn load(text: &str) -> Result<Resolved, Vec<ConfigError>> {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("grofe.toml");
    std::fs::write(&path, text).expect("write");
    crate::config::load_one(&path, &Env::from_vars(None, None))
}

fn rules(text: &str) -> Rules {
    let r = load(text).expect("loads");
    Rules::new(&r.resume, &r.agents.kinds)
}

fn check(r: &Rules, argv: &[&str], cwd: &str) -> Result<String, &'static str> {
    r.check(&words(argv), Path::new(cwd), Path::new("/home/u"))
        .map(String::from)
}

#[test]
fn rule_match() {
    let r = rules(
        "[resume.trust.nvim]\ncommand = [\"nvim\"]\ndir = \"~/code\"\n\
         [resume.trust.opt]\ncommand = [\"/opt/x\"]",
    );
    assert_eq!(check(&r, &["nvim"], "/home/u/code/a"), Ok("nvim".into()));
    assert_eq!(
        check(&r, &["/usr/bin/nvim"], "/home/u/code"),
        Ok("nvim".into())
    );
    assert_eq!(check(&r, &["nvim"], "/home/u/code2"), Err("dir"));
    assert_eq!(check(&r, &["nvim"], "/tmp"), Err("dir"));
    assert_eq!(check(&r, &["vim"], "/home/u/code"), Err("no rule"));
    assert_eq!(check(&r, &["/opt/x"], "/"), Ok("opt".into()));
    assert_eq!(check(&r, &["/usr/bin/x"], "/"), Err("no rule"));
}

#[test]
fn built_ins_and_defaults_off() {
    let on = rules("");
    assert_eq!(
        check(&on, &["claude", "--resume", "a"], "/"),
        Ok("claude".into())
    );
    assert_eq!(check(&on, &["codex"], "/"), Ok("codex".into()));
    assert_eq!(check(&on, &["opencode"], "/"), Ok("opencode".into()));
    let off = rules("[resume]\ndefaults = false");
    assert_eq!(check(&off, &["claude"], "/"), Err("no rule"));
    let dropped = rules("[resume.trust.codex]\nenabled = false");
    assert_eq!(check(&dropped, &["codex"], "/"), Err("no rule"));
    assert_eq!(check(&dropped, &["claude"], "/"), Ok("claude".into()));
}

#[test]
fn legacy_kind_resume_migrates() {
    let text = "[agents.kinds.mine]\nresume = \"mine --again {id}\"";
    let r = load(text).expect("loads");
    let rules = Rules::new(&r.resume, &r.agents.kinds);
    assert_eq!(
        check(&rules, &["mine", "--again", "x"], "/"),
        Ok("mine".into())
    );
    let deprecations: Vec<_> = r
        .warnings
        .iter()
        .filter(|w| w.contains("deprecated"))
        .collect();
    assert_eq!(deprecations.len(), 1);
    assert!(deprecations[0].contains(":2:"), "{deprecations:?}");
}

#[test]
fn trust_dir_over_a_built_in_keeps_its_command() {
    let mut cfg = ConfigResume::default();
    cfg.trust.insert(
        "claude".into(),
        ConfigTrust {
            dir: Some(vec!["/work".into()]),
            ..Default::default()
        },
    );
    let r = Rules::new(&cfg, &BTreeMap::new());
    assert_eq!(check(&r, &["claude"], "/work/x"), Ok("claude".into()));
    assert_eq!(check(&r, &["claude"], "/tmp"), Err("dir"));
}

#[test]
fn config_error_names_the_line() {
    let text = "[resume.trust.x]\ncommand = 3";
    let e = load(text).expect_err("error");
    assert_eq!(
        (e[0].line, e[0].key.as_str()),
        (2, "resume.trust.x.command")
    );
}

#[test]
fn tokens_are_32_url_safe_chars_and_differ() {
    let mut s = Resume7577::default();
    let (a, b) = (
        s.new_token(PaneId(1)).unwrap(),
        s.new_token(PaneId(2)).unwrap(),
    );
    assert_ne!(a, b);
    let ok = |t: &String| {
        t.len() == 32
            && t.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    };
    assert!(ok(&a) && ok(&b));
}

#[test]
fn dir_is_checked_on_the_canonical_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().canonicalize().expect("root");
    let (code, other) = (root.join("code"), root.join("other"));
    std::fs::create_dir_all(&code).expect("code");
    std::fs::create_dir_all(&other).expect("other");
    std::os::unix::fs::symlink(&other, code.join("link")).expect("link");
    let text = format!(
        "[resume.trust.nvim]\ncommand = [\"nvim\"]\ndir = \"{}\"",
        code.display()
    );
    let r = rules(&text);
    let at = |p: PathBuf| {
        r.check(&words(&["nvim"]), &p, Path::new("/h"))
            .map(String::from)
    };
    assert_eq!(at(code.clone()), Ok("nvim".into()));
    assert_eq!(at(code.join("../other")), Err("dir"));
    assert_eq!(at(code.join("link")), Err("dir"));
}
