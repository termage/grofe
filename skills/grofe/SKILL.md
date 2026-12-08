---
name: grofe
description: Run long commands, tests and other agents in grofe panes, wait for their exit status and read their output. Use when you are inside a grofe pane ($GROFE is set) and want work to run beside you.
---
<!-- grofe-managed: `grofe agent setup --skill` rewrites this file; remove this line to keep your edits -->

# Working in grofe panes

Start work in a labelled pane. It stays open after the command exits.

    grofe pane run --label tests -- make test     # prints the pane id, e.g. %12
    grofe pane run --split below --ratio 30 --label logs -- tail -f app.log

Wait for the result. `wait` exits with the command's own status (128+n when
a signal n killed it); `--for 30s` gives up after 30 seconds with status 1 and
leaves the pane running.

    grofe pane wait tests --for 10m
    grofe pane run --wait -- cargo build          # run and wait in one call

Read and type into a pane with the tmux verbs and the `%id` that `run` printed
(`grofe pane wait` also takes the label):

    grofe capture-pane -p -t %12 -S -200        # screen plus 200 lines of scrollback
    grofe send-keys -t %12 -l 'y' \; send-keys -t %12 Enter

Start another agent and watch it:

    grofe agent new                               # see `grofe agent --help`
    grofe agent list

Grofe's own exit codes: 2 bad arguments, 3 target missing, ambiguous or label
taken, 4 server unreachable. `run --wait` and `wait` return the child's status
instead, so a child exiting 3 reads as 3.

Stream pane events instead of polling with `grofe control` and `subscribe`.
