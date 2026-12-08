{{#include ../../agents.md}}

## Automate

Scripts and coding agents start work in a pane and wait for it with two verbs.
A label is the pane option `@label`; a target is a pane id (`%12`), an exact
label, or any tmux target, in that order.

```sh
grofe pane run --label tests -- make test        # prints the pane id
grofe pane wait tests --for 10m                  # exits with the command's status
grofe pane run --split below --ratio 30 --wait -- cargo build
```

A pane with a label or `--wait` stays open after its command exits. `wait`
returns the command's status (128 plus the signal when it was killed) and, with
`--for`, exits 1 after the time while the pane keeps running. Exit codes of
grofe itself: 2 bad arguments, 3 target missing, ambiguous or label taken,
4 server unreachable, 130 interrupted. Read a pane with `capture-pane -p -t`
and type into it with `send-keys -t`.

`grofe agent setup --skill claude` (or `codex`) installs a skill that teaches
the agent these verbs. It only writes a file carrying the `grofe-managed`
marker line, so a skill you wrote yourself is left alone; `grofe agent setup
--status` shows it as installed, not installed or user-owned.
