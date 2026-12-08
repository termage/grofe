# Remote to local clipboard

## Goal

- A copy made on a remote machine (`grofe -r host`), by a program or in copy mode, reaches the local terminal as OSC 52, once, with no new code: this work proves the existing path and documents it.

## Decisions

- One direction only: remote to local. Nothing on the remote can read the local clipboard (user decision 2026-12-07).
- The path stays as it is: the remote server's OSC 52 rides the attach stream to the local terminal (`passthrough.rs` `send_clipboard`, `on_copy`).
- Ruling 2026-12-08: no new clipboard code or options. `clipboard-command`, `clipboard-write` and `clipboard-max` are dropped; a local clipboard command and a size cap may return only if a real terminal shows the need.
- A program's OSC 52 needs `set-clipboard on` on the remote; copy mode works with the default `external`.

## Acceptance criteria

- OSC 52 from a remote pane reaches the local client's outer terminal stream (`remote_osc52_reaches_client`).
- A program's OSC 52 is ignored under the default `set-clipboard external`.
- A copy-mode yank on the remote reaches it too (`remote_copy_mode_yank`).
- A nested grofe (a local grofe pane running `grofe -r host`) delivers exactly one copy (`nested_grofe_delivers_one_copy`).
- Copies keep arriving after the link drops and reconnects (`copies_arrive_after_a_reconnect`; the fake-ssh harness kills the proxy cheaply).
- docs/remote.md and the book explain the path and the `set-clipboard` setting.

## Out of scope

- A local clipboard command for terminals without OSC 52, and a copy size option.
- Local to remote clipboard reads (`get-clipboard` from the host clipboard).
- Images on the clipboard.
- A clipboard channel on the proxy mux.
