# grofe pane run, wait, capture, send by label, and an agent skill

## Goal

- Agents and scripts start a command in a labelled pane, wait for its exit status, read and type into it with four short verbs, and a shipped skill teaches coding agents to use them.

## Decisions

- Four new verbs under a `grofe pane` group (like `grofe agent`), because `run` and `send` are already tmux aliases for `run-shell` and `send-keys` in both dialects. They are thin wrappers over what exists (`split-window`/`new-window`, `remain-on-exit`, `capture-pane`, `send-keys`, pane-died events); no new server machinery beyond label lookup and an exit-status waiter.
- A label is the pane user option `@label`. Targets for the new verbs resolve in this order: pane id `%N`, exact label, then any tmux target. An ambiguous label exits 3 and changes nothing.
- Exit codes follow Rex's CLI so agent skills port: 0 ok, 1 failure, 2 bad command line, 3 target not found or ambiguous, 4 server unreachable, 130 interrupted; `wait` returns the child's own status.
- The skill lives in the repo at `skills/grofe/SKILL.md` and is installed by `grofe agent setup --skill <kind>`, which writes only a file it owns (a `grofe-managed` marker line) and never overwrites a user's file.
- `run`, `send` and every tmux command keep their tmux meaning in both dialects.

## Commands

- `grofe pane run [--label L] [--split right|left|above|below] [--ratio PCT] [--window] [-t TARGET] [-c DIR] [--keep-open] [--wait] [--json] -- CMD...`
  - Default: a new window in the current session; `--split` splits TARGET (default the caller's pane, else the active pane).
  - Prints the new pane id (`%12`), or JSON `{"pane":"%12","label":"tests"}` with `--json`.
  - `--wait` blocks and exits with the command's status.
  - The pane stays open after exit when `--keep-open` or `--wait` is given (`remain-on-exit on` for that pane).
- `grofe pane wait TARGET [--for DURATION] [--json]`: blocks until the pane's command exits; exits with its status (status above 255 modulo 256). Exits 3 if the target is gone before it started waiting, 1 on timeout with `--for`.
- `grofe pane capture TARGET [--lines N] [--trim] [--unwrap]`: prints screen plus scrollback as text.
- `grofe pane send TARGET [--submit] [TEXT]`: sends TEXT literally (stdin when omitted); `--submit` pastes then presses Enter; one trailing newline of TEXT is dropped.

## Acceptance criteria

- `grofe pane run --label tests -- sh -c 'exit 7'` then `grofe pane wait tests` exits 7.
- `grofe pane run --wait -- sh -c 'exit 3'` exits 3, the child's status, even though 3 is also a grofe code.
- `grofe pane run --split below --ratio 30 -- tail -f log` splits the caller's pane, new pane 30% tall.
- `grofe pane wait` on a pane whose command already exited (kept open) returns that status at once.
- `grofe pane wait tests --for 1s` on a running `sleep 10` exits 1 after about a second; the pane keeps running.
- `grofe pane capture tests --trim` prints the pane text without trailing blank lines; `--unwrap` joins soft-wrapped lines.
- `grofe pane send tests --submit 'make test'` runs `make test` in that pane; `printf 'y\n' | grofe pane send tests` types `y` without Enter.
- A label used by two panes makes every verb exit 3 with `ambiguous label "tests": %3 %7`.
- A missing target exits 3; an unreachable server exits 4; a bad flag exits 2 with usage.
- `grofe pane run --label tests` when `tests` already exists exits 3 and starts nothing.
- `grofe agent setup --skill claude` writes `~/.claude/skills/grofe/SKILL.md`; `--skill codex` writes the Codex equivalent path; running it again updates a grofe-managed file and leaves a file without the marker alone, saying so.
- `grofe agent setup --status` shows the skill as installed, not installed, or user-owned.
- The skill tells an agent: start work with `grofe pane run --label`, wait with `grofe pane wait`, read with `grofe pane capture --trim`, answer prompts with `grofe pane send --submit`, start another agent with `grofe agent new` and watch it with `grofe agent list`.
- The book gains an "Automate" page with the four verbs, exit codes and the skill.

## Edge cases

- Label with unicode (`tést`) works; a label with `:` or whitespace is rejected with exit 2.
- `grofe pane run` with no command after `--` exits 2.
- `grofe pane run` from outside any grofe session without `-t`: new window in the most recently used session; no session at all exits 3.
- Command killed by a signal: `wait` exits 128 + signal number.
- `grofe pane wait` interrupted by Ctrl-C exits 130 and leaves the pane alone.
- Two concurrent `grofe pane wait tests` both receive the status.
- Pane closed (killed) while waiting: exits 1 with `pane closed before the command reported an exit`.
- `grofe pane send` of 1 MB from stdin arrives whole, in order.
- `grofe pane capture` of a pane with 100k lines of scrollback finishes and prints them all.
- Skill install when `~/.claude/skills` does not exist creates it.

## Test list

- integration `run_wait_status` (tests/run_wait.rs): exit 7 and exit 3 cases above.
- integration `run_split_ratio`: pane height is 30% of the window (±1 row).
- integration `wait_already_exited`, `wait_timeout`, `wait_signal_128`, `wait_two_waiters`, `wait_pane_killed`.
- integration `capture_trim_unwrap`: fixed output with soft wraps, compare exact text.
- integration `send_submit_and_stdin`: pane runs `cat`, capture shows the sent text.
- integration `label_ambiguous_exit3`, `label_missing_exit3`, `label_taken_exit3`, `label_invalid_exit2`.
- integration `server_unreachable_exit4`: `-S` to a missing socket.
- bats `cli.bats`: `grofe pane run --help` lists the flags; exit 2 on `grofe pane run --bogus`.
- integration `skill_install_owned` and `skill_install_respects_user_file` with `HOME` in a temp dir.
- integration `tmux_aliases_unchanged`: `grofe run "echo hi"` still runs `run-shell` and `grofe send Enter` still runs `send-keys`.

## Out of scope

- `rex events`-style streaming: `grofe control` with `subscribe` already covers it; the skill points to it.
- Running on another host (`-r host` remote targets for these verbs); later.
- `send-key` with key names (use `grofe pane send-keys`).
