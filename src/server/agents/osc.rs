//! Parser for the body of an `OSC 7501` agent status report, as Program
//! Status Protocol 0.4 defines it.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT;

use super::{Extra, ReportState, sanitize, valid_kind};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Osc7501 {
    Query,
    Report {
        state: ReportState,
        blocked: Option<String>,
        msg: Option<String>,
        app: Option<String>,
        extra: Extra,
    },
}

/// What a pane's OSC 7501 query is answered with.
pub(crate) const QUERY_REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error,clear:kinds=permission,question,auth\x1b\\";

const MAX_TITLE: usize = 192;
const MAX_MSG: usize = 2048;

/// Parses the body after `7501;` (Program Status Protocol 0.4): `?` or
/// `key=value` pairs joined by `:`. A repeated key takes its last value.
/// Returns `None` without a known `state` or with an invalid `id`; a bad
/// `msg`, `title`, `kind`, `app` or `progress` is dropped alone.
pub fn parse(body: &[u8]) -> Option<Osc7501> {
    let body = std::str::from_utf8(body).ok()?;
    if body == "?" {
        return Some(Osc7501::Query);
    }
    let mut state = None;
    let mut blocked = None;
    let mut msg = None;
    let mut app = None;
    let mut id = Some(String::new());
    let mut progress = None;
    let mut title = None;
    for pair in body.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "state" => state = ReportState::parse(value),
            "kind" => {
                blocked = ["permission", "question", "auth"]
                    .contains(&value)
                    .then(|| value.to_string());
            }
            "msg" => msg = text(value, MAX_MSG),
            "title" => title = text(value, MAX_TITLE).map(|t| sanitize(&t)),
            "app" => app = valid_kind(value).then(|| value.to_string()),
            "id" => id = path(value),
            "progress" => {
                progress = value
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| value.parse().ok().filter(|p| *p <= 100))
                    .flatten();
            }
            _ => {}
        }
    }
    let state = state?;
    let shows_progress = matches!(
        state,
        ReportState::Set(super::AgentState::Working | super::AgentState::Blocked)
    );
    Some(Osc7501::Report {
        state,
        blocked,
        msg,
        app,
        extra: Extra {
            id: id?,
            progress: progress.filter(|_| shows_progress),
            title,
        },
    })
}

/// Base64 (padding optional) of UTF-8 text of at most `max` bytes with no
/// control character.
fn text(value: &str, max: usize) -> Option<String> {
    let bytes = STANDARD_PAD_INDIFFERENT.decode(value).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    (text.len() <= max && !text.chars().any(char::is_control)).then_some(text)
}

/// The record path of an `id`: `a/b` kept, `""`, `/` and `root` the root
/// (`""`), anything with a segment outside `[A-Za-z0-9_.+-]{1,32}` none.
fn path(value: &str) -> Option<String> {
    if matches!(value, "/" | "root") {
        return Some(String::new());
    }
    let valid = |seg: &str| {
        (1..=32).contains(&seg.len())
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
    };
    (value.is_empty() || value.split('/').all(valid)).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD;

    use super::super::AgentState;
    use super::*;

    const WORKING: ReportState = ReportState::Set(AgentState::Working);

    struct Rep {
        state: ReportState,
        blocked: Option<String>,
        msg: Option<String>,
        app: Option<String>,
        extra: Extra,
    }

    fn report(body: &str) -> Option<Rep> {
        match parse(body.as_bytes())? {
            Osc7501::Report {
                state,
                blocked,
                msg,
                app,
                extra,
            } => Some(Rep {
                state,
                blocked,
                msg,
                app,
                extra,
            }),
            Osc7501::Query => None,
        }
    }

    fn b64(s: &str) -> String {
        STANDARD.encode(s)
    }

    #[test]
    fn osc_all_states() {
        for (name, want) in [
            ("idle", ReportState::Set(AgentState::Idle)),
            ("working", WORKING),
            ("done", ReportState::Set(AgentState::Done)),
            ("blocked", ReportState::Set(AgentState::Blocked)),
            ("error", ReportState::Set(AgentState::Error)),
            ("clear", ReportState::Clear),
        ] {
            assert_eq!(report(&format!("state={name}")).unwrap().state, want);
        }
        assert!(report("state=bogus").is_none());
        assert!(report("state=").is_none());
        assert!(parse(b"").is_none());
    }

    #[test]
    fn osc_id_paths() {
        let id = |b: &str| report(b).map(|r| r.extra.id);
        assert_eq!(
            id("state=idle:id=us-east/db").as_deref(),
            Some("us-east/db")
        );
        for root in [
            "state=idle",
            "state=idle:id=",
            "state=idle:id=/",
            "state=idle:id=root",
        ] {
            assert_eq!(id(root).as_deref(), Some(""), "{root}");
        }
        assert_eq!(id("state=idle:id=a.b_c+d-e").as_deref(), Some("a.b_c+d-e"));
        let long = format!("state=idle:id={}", "x".repeat(33));
        for bad in [
            "state=idle:id=a//b",
            "state=idle:id=a b",
            "state=idle:id=a/",
            long.as_str(),
        ] {
            assert!(report(bad).is_none(), "{bad}");
        }
        let max = format!("state=idle:id={}", "x".repeat(32));
        assert!(report(&max).is_some());
        // The last id wins, a bad earlier one included.
        assert_eq!(id("state=idle:id=a b:id=c").as_deref(), Some("c"));
    }

    #[test]
    fn osc_progress() {
        let progress = |b: &str| report(b).unwrap().extra.progress;
        for (v, want) in [("0", Some(0)), ("55", Some(55)), ("100", Some(100))] {
            assert_eq!(progress(&format!("state=working:progress={v}")), want);
        }
        assert_eq!(progress("state=blocked:progress=7"), Some(7));
        for v in ["101", "-1", "5.5", "+5", "", "x"] {
            assert_eq!(
                progress(&format!("state=working:progress={v}")),
                None,
                "{v}"
            );
        }
        assert_eq!(progress("state=done:progress=50"), None);
        assert_eq!(progress("state=idle:progress=50"), None);
    }

    #[test]
    fn osc_title_msg_limits() {
        let title = |b: &str| report(b).unwrap().extra.title;
        let msg = |b: &str| report(b).unwrap().msg;
        let t = |n: usize| format!("state=working:title={}", b64(&"t".repeat(n)));
        let m = |n: usize| format!("state=working:msg={}", b64(&"m".repeat(n)));
        assert_eq!(title(&t(192)).map(|s| s.len()), Some(192));
        assert_eq!(title(&t(193)), None);
        assert_eq!(msg(&m(2048)).map(|s| s.len()), Some(2048));
        assert_eq!(msg(&m(2049)), None);
        // A control character drops that value only.
        let body = format!(
            "state=working:title={}:msg={}",
            b64("a\x1b[31m"),
            b64("kept")
        );
        let r = report(&body).unwrap();
        assert_eq!((r.extra.title, r.msg.as_deref()), (None, Some("kept")));
        assert_eq!(title(&format!("state=working:title={}", b64("x\ny"))), None);
        // Not base64, not UTF-8.
        assert_eq!(title("state=working:title=!!!"), None);
        assert_eq!(
            title(&format!(
                "state=working:title={}",
                STANDARD.encode([0xff, 0xfe])
            )),
            None
        );
        // Emoji and combining marks, with and without padding.
        let text = "🚀 De\u{301}ploiement";
        assert_eq!(
            title(&format!("state=working:title={}", b64(text))).as_deref(),
            Some(text)
        );
        let bare = b64("hi").trim_end_matches('=').to_string();
        assert_eq!(
            msg(&format!("state=working:msg={bare}")).as_deref(),
            Some("hi")
        );
        assert_eq!(
            report(&format!("state=working:msg={bare}")).unwrap().state,
            WORKING
        );
    }

    #[test]
    fn osc_repeated_key_last_wins() {
        assert_eq!(report("state=idle:state=working").unwrap().state, WORKING);
        assert!(report("state=working:state=bogus").is_none());
        assert_eq!(
            report("state=working:app=a:app=b").unwrap().app.as_deref(),
            Some("b")
        );
    }

    #[test]
    fn pairs_without_equals_and_unknown_keys_are_skipped() {
        let r = report("junk:state=working:future=1:app=cargo").unwrap();
        assert_eq!((r.state, r.app.as_deref()), (WORKING, Some("cargo")));
    }

    #[test]
    fn kind_other_than_three_dropped() {
        let blocked = |b: &str| report(b).unwrap().blocked;
        assert_eq!(blocked("state=blocked:kind=bogus"), None);
        assert_eq!(blocked("state=blocked:kind=auth").as_deref(), Some("auth"));
    }

    #[test]
    fn bad_app_dropped_and_examples() {
        assert_eq!(report("state=done:app=a b").unwrap().app, None);
        let r = report(&format!("state=blocked:kind=permission:msg={}", b64("hi"))).unwrap();
        assert_eq!(r.msg.as_deref(), Some("hi"));
        assert!(report("msg=aGk=").is_none());
        assert_eq!(parse(b"?"), Some(Osc7501::Query));
    }

    #[test]
    fn query_reply() {
        assert_eq!(
            QUERY_REPLY,
            b"\x1b]7501;?:states=idle,working,done,blocked,error,clear:kinds=permission,question,auth\x1b\\"
        );
    }
}
