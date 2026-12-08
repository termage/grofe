# grofe pane run, wait by label, and an agent skill

## Goal

- Agents and scripts start a command in a labelled pane, wait for its exit status, read and type into it with the existing `capture-pane` and `send-keys`, and a shipped skill teaches coding agents to use them.

## Decisions

- Two new verbs under a `grofe pane` group (like `grofe agent`), because `run` is already a tmux alias for `run-shell` in both dialects. They are client-side wrappers over what exists (`new-window`/`split-window`, `respawn-pane`, `remain-on-exit`, the pane-dead format variables); no new server machinery. `wait` polls `display-message`.
- A label is the pane user option `@label`. Targets for the new verbs resolve in this order: pane id `%N`, exact label, then any tmux target. An ambiguous label exits 3 and changes nothing.
- Exit codes follow Rex's CLI so agent skills port: 0 ok, 1 failure, 2 bad command line, 3 target not found or ambiguous, 4 server unreachable, 130 interrupted; `wait` returns the child's own status.
- The skill lives in the repo at `skills/grofe/SKILL.md` and is installed by `grofe agent setup --skill <kind>`, which writes only a file it owns (a `grofe-managed` marker line) and never overwrites a user's file.
- `run`, `send` and every tmux command keep their tmux meaning in both dialects.

## Commands

- `grofe pane run [--label L] [--split right|left|above|below] [--ratio PCT] [-t TARGET] [-c DIR] [--wait] -- CMD...`
  - Default: a new window in the current session; `--split` splits TARGET (default the caller's pane, else the active pane).
  - Prints the new pane id (`%12`).
  - `--wait` blocks and exits with the command's status.
  - The pane stays open after exit when `--label` or `--wait` is given (`remain-on-exit on` for that pane, set before the command starts).
- `grofe pane wait TARGET [--for DURATION]`: blocks until the pane's command exits; exits with its status (128 + n when killed by signal n). Exits 3 if the target is missing, 1 on timeout with `--for` or when the pane closes first.

## Acceptance criteria

- `grofe pane run --label tests -- sh -c 'exit 7'` then `grofe pane wait tests` exits 7.
- `grofe pane run --wait -- sh -c 'exit 3'` exits 3, the child's status, even though 3 is also a grofe code.
- `grofe pane run --split below --ratio 30 -- tail -f log` splits the caller's pane, new pane 30% tall.
- `grofe pane wait tests --for 1s` on a running `sleep 10` exits 1 after about a second; the pane keeps running.
- A label used by two panes makes `wait` exit 3 with `ambiguous label "tests": %3 %7`.
- A missing target exits 3; an unreachable server exits 4; a bad flag exits 2 with usage.
- `grofe pane run --label tests` when `tests` already exists exits 3 and starts nothing.
- `grofe agent setup --skill claude` writes `~/.claude/skills/grofe/SKILL.md`; `--skill codex` writes `~/.codex/skills/grofe/SKILL.md`; running it again updates a grofe-managed file and leaves a file without the marker alone, saying so.
- `grofe agent setup --status` shows each skill as installed, not installed, or user-owned.
- The skill tells an agent: start work with `grofe pane run --label`, wait with `grofe pane wait`, read with `capture-pane -p -t`, answer prompts with `send-keys -t`, start another agent with `grofe agent new` and watch it with `grofe agent list`.
- The book's agents page gains an "Automate" section with the two verbs, exit codes and the skill.

## Edge cases

- A label with `:` or whitespace is rejected with exit 2.
- `grofe pane run` with no command after `--` exits 2.
- Command killed by a signal: `wait` exits 128 + signal number.
- `grofe pane wait` interrupted by Ctrl-C exits 130 and leaves the pane alone.
- Pane closed (killed) while waiting: exits 1 with `pane closed before the command reported an exit`.
- Skill install when `~/.claude/skills` does not exist creates it.

## Test list

- integration (tests/pane_run.rs): exit 7 via `wait` and `--wait` returning 3; split ratio; `wait --for` timeout; killed by signal gives 143; missing, ambiguous and taken labels exit 3; bad flags exit 2; unreachable server exits 4.
- integration: skill install owned, and a user file left alone, with `HOME` in a temp dir.

## Rulings

- `pane capture` and `pane send` were dropped: `capture-pane` and `send-keys` cover them, addressed by the pane id `run` prints. `--json`, `--keep-open` and `--window` were dropped as well.

## Out of scope

- `rex events`-style streaming: `grofe control` with `subscribe` already covers it; the skill points to it.
- Running on another host (`-r host` remote targets for these verbs); later.
- A `pane send` verb; use `send-keys`.
