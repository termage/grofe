# Remote to local clipboard

## Goal

- A copy made on a remote machine (`grofe -r host`), by a program or in copy mode, lands in the local clipboard every time, including when the local terminal cannot do OSC 52.

## Decisions

- One direction only: remote to local. Nothing on the remote can read the local clipboard (user decision 2026-12-07).
- Today's path stays the main one: the remote server's OSC 52 rides the attach stream to the local terminal (`passthrough.rs` `send_clipboard`, `on_copy`).
- New: the local grofe client can write the clipboard itself with a command, for terminals that drop OSC 52. Option `clipboard-command` (client side): `auto` (default) picks `pbcopy` on macOS, `wl-copy` on Wayland, `xclip -selection clipboard` or `xsel -b` on X11; `none` turns it off; any other value is an argv.
- `clipboard-write` decides the route: `osc52` (today), `command`, or `both`. Default `osc52`, so nobody's setup changes silently.
- Applies to local sessions too, since the client is the same code; the remote case is what the tests prove.

## Acceptance criteria

- On a remote session, `printf '\e]52;c;%s\a' "$(printf hello | base64)"` in a pane puts `hello` in the local clipboard with `clipboard-write osc52` when the local terminal supports OSC 52 (checked via the captured outer-terminal byte stream in tests).
- With `clipboard-write command`, the same copy runs the local `clipboard-command` with `hello` on stdin and sends no OSC 52 to the local terminal.
- With `both`, both happen.
- A copy-mode yank (`y`) on the remote reaches the local clipboard the same way.
- A copy larger than the `clipboard-max` option (default 1 MiB) is not forwarded, and a message says `clipboard copy of N bytes over clipboard-max, not forwarded`.
- When the clipboard command fails or is missing, a message names it once per client and grofe keeps running; the OSC 52 route still works under `both`.
- Copies keep working after the remote link drops and reconnects.
- Nested grofe (a local grofe pane running `grofe -r host`) delivers one copy, not two.
- docs/remote.md and the book's clipboard section explain the three routes and how to pick.

## Edge cases

- Empty copy (`OSC 52 ; c ; ST`) clears nothing and sends nothing.
- Invalid base64 in the remote program's OSC 52 is dropped.
- UTF-8 text with emoji and CJK arrives byte for byte.
- Exactly 1 MiB forwarded; 1 MiB + 1 byte not.
- `clipboard-command = "none"` with `clipboard-write command`: nothing is written, one message.
- Two local clients attached to the same remote session: each writes its own clipboard once.
- Selection targets other than `c` (`p`, `s`): forwarded as given via OSC 52; the command route only handles `c` and `p` (primary via `wl-copy -p`, `xclip -selection primary`).

## Test list

- integration `remote_osc52_reaches_client` (tests/remote_clipboard.rs, local ssh-less remote harness used by the remote tests): outer stream contains the OSC 52 with `aGVsbG8=`.
- integration `remote_copy_mode_yank`: same for a copy-mode yank.
- integration `clipboard_command_route`: `clipboard-command` set to a test script that writes stdin to a temp file; file holds `hello`; no OSC 52 in the outer stream.
- integration `clipboard_both_route`.
- integration `clipboard_max_cap`: 1 MiB passes, 1 MiB + 1 blocked with the message.
- integration `clipboard_command_missing_message`: nonexistent command, one message, server alive.
- integration `clipboard_after_reconnect`: kill the link, reconnect, copy still arrives.
- integration `nested_grofe_single_copy`: outer stream has exactly one OSC 52.
- unit `clipboard_command_auto`: picks pbcopy on macOS, wl-copy with `WAYLAND_DISPLAY`, xclip with `DISPLAY`, none otherwise.
- unit `osc52_utf8_roundtrip`, `osc52_bad_base64`, `osc52_empty`.

## Out of scope

- Local to remote clipboard reads (`get-clipboard` from the host clipboard).
- Images on the clipboard.
- A clipboard channel on the proxy mux.
