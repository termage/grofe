# Program Resume Protocol (OSC 7577) and resume rules

## Goal

- Any program can tell grofe how to resume it (Rex's Program Resume Protocol), and one `[resume]` rules table decides what grofe actually runs after a restart.

## Decisions

- Implement OSC 7577 as Rex documents it (superlogical.com/rex/docs/build/program-resume, revision 0.6, 2026-12-01): token in `OSC7577_TOKEN`, `mac` = SHA-256 hex of `<body before :mac=>:<token>`. Wire format only, no text or code copied.
- A `[resume]` table in the TOML config replaces the per-kind `resume = "..."` templates (`src/server/agents/kinds.rs`, `[agents.kinds.<name>] resume`) as the one place that decides what may resume.
- Resume stays a hint: grofe never runs a command no rule allows, and a refused or failed resume leaves a shell in the saved directory, as today.
- The saved resume argv keeps today's shape (`PaneSnap.resume`) and binding to a process (pid plus start time, `src/server/resume.rs`).
- Rules for claude, codex and opencode ship built in, matching today's templates; `resume.defaults = false` removes all built-ins.

## Config shape

```toml
[resume]
defaults = true                 # built-in rules on

[resume.trust.claude]
command = ["claude"]            # argv[0] to match, bare name or absolute path
dir = ["~/code", "~/personal"]  # optional: only resume when cwd is under one of these
flags = { "--model" = "drop", "--resume" = { action = "keep", values = 1 } }
unknown-flags = "refuse"        # keep | drop | refuse (default refuse)

[resume.trust.lazygit]
command = ["lazygit"]

[resume.trust.codex]
enabled = false                 # removes a built-in rule
```

## Acceptance criteria

- grofe sets `OSC7577_TOKEN` (32 chars of `[A-Za-z0-9_-]`, from the OS RNG) in the environment of the first process of every new pane; each pane gets its own token.
- A valid report `pid=..:time=..:argv=..:cwd=..:mac=..` from a process in that pane stores a resume record for that pid.
- A report with a wrong `mac`, a `time` more than 60 s from the server clock, or a reused (`pid`,`time`) pair is ignored and logged at debug.
- A report that passes the mac but breaks the grammar (relative argv[0], argv with zero elements, both `argv` and `clear`, an unknown key listed in `need`) is rejected and removes every record of that pid.
- `clear=1` removes that pid's record.
- When the reporting pid exits, its record is dropped (as today's resume binding does).
- argv elements and cwd are base64 decoded; each argv element becomes exactly one argument, with no shell parsing, on restore.
- On save, a pane's resume argv is the latest record of its foreground process that a rule allows, else today's hook-derived agent resume if a rule allows it, else none.
- A rule allows a record when `command` matches argv[0] (bare name, or the basename of an absolute path), the cwd is under one of `dir` when `dir` is set, and every flag is handled: `keep` keeps it, `drop` removes it (and its values), `refuse` refuses the whole record; flags not listed follow `unknown-flags`.
- `~` in `dir` is the home of the user the server runs as.
- The built-in claude, codex and opencode rules reproduce today's resume commands for hook-reported sessions: existing tests for `claude --resume {id}`, `codex resume {id}` and `opencode --session {id}` keep passing.
- `[agents.kinds.<name>] resume = "..."` still loads, is turned into an equivalent `[resume.trust.<name>]` rule, and logs one deprecation message naming the file and line.
- `grofe show-messages` (or `agent explain`) names the rule that allowed or refused each pane's resume, with the reason (`no rule`, `dir`, `flag --x refused`, `bad mac`).
- A server running as root accepts no 7577 report unless `resume.allow-root = true`.
- A config error in `[resume]` names the file and line, and the last good rules stay in force on reload.
- The book gains a "Resume" page: protocol, rules, examples for lazygit and nvim, and debugging.

## Edge cases

- Token absent from the environment (program started by something that cleared env): reports are ignored.
- A child process (not the pane's first process) sends a report with the inherited token: accepted, bound to its own pid.
- Two reports from the same pid: the later one replaces the earlier.
- argv[0] `./run.sh`: rejected (relative).
- argv of 64 elements accepted; 65 accepted too (64 is a minimum, cap at 1024, reject above).
- argv element with a newline or unicode (`"Grüße\n"`) passes through as one argument byte for byte.
- cwd that no longer exists at restore: shell in the pane's saved directory, resume skipped and logged.
- Clock skew: `time` 59 s ahead accepted, 61 s rejected.
- Report body over 2048 bytes accepted up to the 4096-byte sequence cap, rejected above.
- `dir = "~/code"` given as a string instead of a list is accepted.
- Rule matching an absolute path `/usr/bin/nvim` with `command = ["nvim"]` matches; `command = ["/opt/nvim"]` does not.
- Server restarted with a new token: old records in the save file are still honoured (the mac was checked when they arrived).

## Test list

- unit `mac_valid`: body `pid=74877:time=1795543200:clear=1` with token `dummy-token-replace-me` verifies against `sha256("pid=74877:time=1795543200:clear=1:dummy-token-replace-me")`.
- unit `mac_wrong_token`, `time_skew_61s`, `replay_same_pid_time`: each ignored.
- unit `grammar_rejects`: relative argv[0], empty argv, argv plus clear, `mac` not last; each rejected.
- unit `argv_decode`: `argv=bnZpbQ==,LVM=` gives `["nvim","-S"]`; unicode and newline elements round-trip.
- unit `rule_match`: bare name, absolute path basename, dir under and not under, `~` expansion.
- unit `rule_flags`: keep, drop with 1 value, refuse, unknown-flags drop and refuse.
- unit `legacy_kind_resume_migrates`: `[agents.kinds.claude] resume = "claude --resume {id}"` becomes an equivalent rule and one deprecation message.
- unit `config_error_line`: bad `flags` value reports file:line.
- integration `resume_7577_restore` (tests/resume_7577.rs): a pane runs a script that sends a valid report for `sleep 300`, kill and restart the server, pane runs `sleep 300` in the reported cwd.
- integration `resume_refused_no_rule`: same with no rule for `sleep`, pane comes back as a shell in its cwd; `agent explain` says `no rule`.
- integration `resume_token_per_pane`: two panes see different `OSC7577_TOKEN` values.
- integration `resume_clear`: report then `clear=1`, restart gives a shell.
- integration `resume_pid_exit_drops`: reporting process exits before save, no resume in state.json.
- integration `resume_root_off`: under a root server (container e2e), reports ignored without `allow-root`.
- existing agent resume tests for claude, codex and opencode pass unchanged.

## Out of scope

- A `detect` rule that resumes programs which never report (Rex's `detect = true`, e.g. ssh); later, once rules exist.
- Environment variables in resume records (the protocol has none).
- A feature query for 7577 (the protocol has none).

## Rulings

- Per-flag rules (`flags`, `unknown-flags`) are out of scope: a rule allows a program (and an
  optional `dir`), with the arguments it reported. `rule_flags` and the `flag --x refused` reason
  are dropped.
- Records are not kept in a separate list: the latest allowed report or hook-derived resume is
  the pane's `resume`, bound to the reporting pid. A later hook resume replaces a report and the
  other way round.
- The reported `cwd` is checked against `dir`; restore uses the pane's saved directory.
- Reasons are shown by `agent explain` (`no rule`, `dir`, `bad grammar`, `report ignored: bad
  mac|bad time|replay`), not logged; it also works on a pane that is not an agent.
- A bare argv[0] (`nvim`) is accepted; relative means a path with a slash that is not absolute.
- The mac uses `ring`, already in the tree through rustls. The root and `allow-root` case has no
  container e2e yet.
- Security: argv[0] of a report must be a plain word or path (no shell syntax), since a one-word
  argv restores through `$SHELL -c`. The `dir` check uses the pane's own canonical directory,
  never the reported `cwd`. With no OS random bytes a pane gets no token.
