//! `grofe pane run` and `grofe pane wait`: start a command in a labelled pane
//! and wait for its exit status. Thin wrappers over the tmux commands the
//! server already runs; a label is the pane option `@label`.
//!
//! Exit codes: 0 ok, 1 failure, 2 bad command line, 3 target missing,
//! ambiguous or label taken, 4 server unreachable, 130 interrupted (SIGINT).

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: pane run [--label L] [--split right|left|above|below] [--ratio PCT] \
[-t TARGET] [-c DIR] [--wait] -- CMD...\n       pane wait TARGET [--for DURATION]";

/// How often `wait` looks at the pane.
// ponytail: polling `display-message`; a wait costs one process per tick.
const POLL: Duration = Duration::from_millis(100);

type Fail = (u8, String);

pub fn run(socket: &Path, args: &[String]) -> ExitCode {
    let result = match args.first().map(String::as_str) {
        Some("run") => run_cmd(socket, &args[1..]),
        Some("wait") => wait_cmd(socket, &args[1..]),
        _ => Err((2, USAGE.to_string())),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err((code, msg)) => {
            eprintln!("grofe: {msg}");
            ExitCode::from(code)
        }
    }
}

/// Runs this binary against `socket` with tmux-style `args`; its stdout.
fn tmux(socket: &Path, args: &[&str]) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = Command::new(exe)
        .arg("-S")
        .arg(socket)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn require_server(socket: &Path) -> Result<(), Fail> {
    UnixStream::connect(socket)
        .map(drop)
        .map_err(|e| (4, format!("no server on {}: {e}", socket.display())))
}

/// `%id`, exact label, then any tmux target; the pane id.
fn resolve(socket: &Path, target: &str) -> Result<String, Fail> {
    let hits = labelled(socket, target)?;
    match hits.as_slice() {
        [] => tmux(
            socket,
            &["display-message", "-p", "-t", target, "#{pane_id}"],
        )
        .map_err(|_| (3, format!("no pane {target:?}"))),
        [one] => Ok(one.clone()),
        many => Err((3, format!("ambiguous label {target:?}: {}", many.join(" ")))),
    }
}

/// The panes labelled exactly `label`; none for a pane id.
fn labelled(socket: &Path, label: &str) -> Result<Vec<String>, Fail> {
    if label.starts_with('%') {
        return Ok(vec![]);
    }
    let all =
        tmux(socket, &["list-panes", "-a", "-F", "#{pane_id} #{@label}"]).map_err(|e| (1, e))?;
    Ok(all
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, name)| *name == label)
        .map(|(id, _)| id.to_string())
        .collect())
}

fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

fn run_cmd(socket: &Path, args: &[String]) -> Result<u8, Fail> {
    let bad = |m: &str| (2, format!("{m}\n{USAGE}"));
    let (mut label, mut split, mut ratio, mut target, mut dir) = (None, None, None, None, None);
    let mut wait = false;
    let mut it = args.iter();
    let command: Vec<&String> = loop {
        let Some(a) = it.next() else {
            return Err(bad("missing -- CMD"));
        };
        let val = |it: &mut std::slice::Iter<String>| {
            it.next()
                .cloned()
                .ok_or_else(|| bad(&format!("{a} needs a value")))
        };
        match a.as_str() {
            "--" => break it.collect(),
            "--wait" => wait = true,
            "--label" => label = Some(val(&mut it)?),
            "--split" => split = Some(val(&mut it)?),
            "--ratio" => ratio = Some(val(&mut it)?),
            "-t" => target = Some(val(&mut it)?),
            "-c" => dir = Some(val(&mut it)?),
            f => return Err(bad(&format!("unknown argument {f}"))),
        }
    };
    if command.is_empty() {
        return Err(bad("missing CMD"));
    }
    if label.as_deref().is_some_and(|l| {
        l.is_empty() || l.starts_with('%') || l.contains(':') || l.contains(char::is_whitespace)
    }) {
        return Err(bad("a label has no spaces or colons"));
    }
    let dirs: &[&str] = match split.as_deref() {
        None => &[],
        Some("right") => &["-h"],
        Some("left") => &["-h", "-b"],
        Some("below") => &["-v"],
        Some("above") => &["-v", "-b"],
        Some(s) => return Err(bad(&format!("unknown --split {s}"))),
    };
    let size = match ratio.as_deref().map(str::parse::<u8>) {
        Some(Ok(p @ 1..=99)) => Some(format!("{p}%")),
        Some(_) => return Err(bad("--ratio is a percentage from 1 to 99")),
        None => None,
    };
    require_server(socket)?;
    if let Some(l) = &label
        && !labelled(socket, l)?.is_empty()
    {
        return Err((3, format!("label {l:?} is taken")));
    }
    let target = target.map(|t| resolve(socket, &t)).transpose()?;
    let fail = |e: String| (1, e);
    let mut create = vec!["-d", "-P", "-F", "#{pane_id}"];
    if split.is_some() {
        create.extend(dirs);
        if let Some(s) = &size {
            create.extend(["-l", s]);
        }
    }
    if let Some(d) = &dir {
        create.extend(["-c", d]);
    }
    if let Some(t) = &target {
        create.extend(if split.is_some() {
            vec!["-t", t]
        } else {
            vec!["-a", "-t", t]
        });
    }
    let verb = if split.is_some() {
        "split-window"
    } else {
        "new-window"
    };
    let mut argv = vec![verb];
    argv.extend(create);
    let id = tmux(socket, &argv).map_err(fail)?;
    // The pane is kept before the command starts: a quick exit cannot close it.
    if wait || label.is_some() {
        tmux(
            socket,
            &["set-option", "-p", "-t", &id, "remain-on-exit", "on"],
        )
        .map_err(fail)?;
    }
    if let Some(l) = &label {
        tmux(socket, &["set-option", "-p", "-t", &id, "@label", l]).map_err(fail)?;
    }
    let line = command
        .iter()
        .map(|a| quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    tmux(socket, &["respawn-pane", "-k", "-t", &id, &line]).map_err(fail)?;
    println!("{id}");
    if wait {
        wait_for(socket, &id, None)
    } else {
        Ok(0)
    }
}

fn wait_cmd(socket: &Path, args: &[String]) -> Result<u8, Fail> {
    let bad = (2, format!("missing or unknown argument\n{USAGE}"));
    let (target, limit) = match args {
        [t] if !t.starts_with('-') => (t, None),
        [t, f, d] if f == "--for" && !t.starts_with('-') => (
            t,
            Some(duration(d).ok_or((2, format!("bad duration {d:?}")))?),
        ),
        _ => return Err(bad),
    };
    require_server(socket)?;
    let id = resolve(socket, target)?;
    wait_for(socket, &id, limit)
}

/// `500ms`, `2s`, `3m`, `1h` or plain seconds.
fn duration(s: &str) -> Option<Duration> {
    let (n, unit) = s.split_at(
        s.find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(s.len()),
    );
    let n: f64 = n.parse().ok()?;
    let secs = match unit {
        "" | "s" => n,
        "ms" => n / 1000.0,
        "m" => n * 60.0,
        "h" => n * 3600.0,
        _ => return None,
    };
    Duration::try_from_secs_f64(secs).ok()
}

/// Blocks until the pane's command has exited: its status, 128 + n for
/// signal n; 1 on timeout or when the pane goes away first.
fn wait_for(socket: &Path, id: &str, limit: Option<Duration>) -> Result<u8, Fail> {
    let start = Instant::now();
    loop {
        let state = tmux(
            socket,
            &[
                "display-message",
                "-p",
                "-t",
                id,
                "#{pane_dead} #{pane_dead_status} #{pane_dead_signal}",
            ],
        )
        .map_err(|_| {
            (
                1,
                "pane closed before the command reported an exit".to_string(),
            )
        })?;
        let mut f = state.split(' ');
        if f.next() == Some("1") {
            let num = |s: Option<&str>| s.and_then(|s| s.parse::<i32>().ok());
            let (status, signal) = (num(f.next()), num(f.next()));
            return Ok(match (signal, status) {
                (Some(sig), _) => (128 + sig) as u8,
                (None, Some(st)) => (st & 0xff) as u8,
                _ => 1,
            });
        }
        if limit.is_some_and(|l| start.elapsed() >= l) {
            return Err((1, "timed out; the pane keeps running".to_string()));
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration("1s"), Some(Duration::from_secs(1)));
        assert_eq!(duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(duration("2m"), Some(Duration::from_secs(120)));
        assert_eq!(duration("x"), None);
    }
}
