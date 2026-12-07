# Program Status Protocol 0.4 (OSC 7501)

## Goal

- grofe reads OSC 7501 exactly as Rex's Program Status Protocol 0.4 defines it, so any program written for Rex reports its state in grofe too.

## Decisions

- grofe already parses OSC 7501 (`src/server/agents/osc.rs`); this spec closes the gaps to protocol 0.4, it does not add a second parser.
- Reference: superlogical.com/rex/docs/build/program-status (revision 0.4, 2026-10-10). The spec carries no licence statement; grofe implements the published wire format only and copies no text or code.
- One record store per pane: today's agent record is the root record; `id` paths add child records under it.
- Agents still come from hooks and screen detection; a 7501 report is one more source, with the precedence it has today.

## Acceptance criteria

- A report `state=working:app=cargo` sets the pane's root record to working with app `cargo`.
- All six states are accepted: `idle`, `working`, `done`, `blocked`, `error`, `clear`. An unknown `state` value drops the whole report.
- `id=a/b` creates or replaces the child record `a/b`; segments match `[A-Za-z0-9_.+-]{1,32}`; an invalid `id` drops the report.
- `progress=0..100` is kept on `working` and `blocked` records and shown in the sidebar and picker as `NN%`; any other value, or progress on another state, is ignored.
- `title` (base64, at most 192 decoded bytes) and `msg` (at most 2048) are decoded as UTF-8; a value that fails to decode, is too long, or holds control characters is dropped and the rest of the report is kept.
- Each report replaces its record completely: a `working` report without `title` clears an earlier title.
- `state=clear` removes the record and all its children.
- A `working` or `blocked` record is dropped when the pane's foreground process exits or an OSC 133 `A` (new prompt) arrives; `done` and `error` survive both.
- Pairs without `=` are skipped, unknown keys ignored, a repeated key takes its last value.
- A sequence over 4096 bytes is dropped whole; a pane keeps at most 256 records, and a report that would make a 257th is dropped.
- The query `OSC 7501 ; ? ST` is answered `OSC 7501 ; ? : states=idle,working,done,blocked,error,clear : kinds=permission,question,auth ST`, replacing today's `ok` reply.
- Child records show in the sidebar and picker under their pane's row, indented, with title, state and progress.
- New format variables `agent_id`, `agent_progress` and `agent_title` work in `grofe agent list -F`, and the `agent-changed` event carries the same three fields; `agent list` prints one line per record, children after their root.
- The pane's attention state (what `prefix u` jumps to) is the most urgent of its records: blocked, then error, then done, then working, then idle.
- docs/agents.md and the book's agents page describe the protocol keys and link the Rex spec.

## Edge cases

- Empty body `7501;` and body `state=` are dropped.
- `id=` (empty) and `id=/` mean the root record, as today.
- `progress=100` on `working` is kept; `progress=101`, `-1`, `5.5` are ignored.
- `msg` decoding to 2048 bytes exactly is kept; 2049 bytes is dropped.
- `title` holding emoji and combining marks (`🚀 Déploiement`) renders with correct width in the sidebar.
- `title` holding `\x1b[31m` after decoding is dropped.
- Base64 without padding is accepted.
- Two panes reporting the same `id` keep separate records.
- A report wrapped in tmux passthrough (`ESC P tmux; ...`) is handled the same as a bare one.
- The BEL terminator and `ESC \` are both accepted.

## Test list

- unit `osc_all_states`: each of the six states parses; `state=bogus` returns None.
- unit `osc_id_paths`: `id=us-east/db` gives two segments; `id=a//b`, `id=` + 33 chars, `id=a b` drop the report.
- unit `osc_progress`: 0, 55, 100 kept on working; 101, -1, 5.5 ignored; 50 on `done` ignored.
- unit `osc_title_msg_limits`: 192-byte title kept, 193 dropped; 2048-byte msg kept, 2049 dropped; control char in decoded title dropped, rest kept.
- unit `osc_repeated_key_last_wins`: `state=idle:state=working` is working.
- unit `osc_length_cap`: 4097-byte sequence dropped.
- unit `query_reply`: `?` produces the exact reply bytes above.
- integration `status_child_records` (tests/agents_osc.rs): print three child reports from a pane, `agent list -F '#{agent_id}'` prints the root and the three child ids.
- integration `status_clear_removes_children`: `id=a` and `id=a/b` then `state=clear:id=a` leaves neither.
- integration `status_drop_on_prompt`: working record, then OSC 133 A, record gone; done record survives it.
- integration `status_drop_on_exit`: `sh -c 'printf <working>; exit 0'` leaves no working record.
- integration `status_record_cap`: 257 distinct ids leave 256 records.
- integration `status_attention_order`: root working + child blocked makes the pane blocked for `agent next`.
- integration `status_tmux_wrapped`: the same report inside tmux passthrough gives the same record.
- golden `sidebar_children_progress`: sidebar render with a child record at 42% matches the golden.

## Out of scope

- Sending 7501 to the outer terminal (grofe consumes it, as today).
- A grofe-specific extension of the protocol.
