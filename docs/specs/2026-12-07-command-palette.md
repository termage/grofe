# Command palette

## Goal

- One overlay, `prefix C-Space`, where typing fuzzy-filters every bound key, every grofe command and every Lua action at once, and Enter runs the selection.

## Decisions

- New `command-palette` command; the key menu (`prefix Space`) stays key-to-run with `C-f` and `/` search, unchanged.
- Built on the shared list widget (`src/server/listview.rs`, `src/server/listdraw.rs`) and its existing fuzzy matcher; no new crate, no second matcher.
- Rows come from three sources: key bindings of every key table (as in the key menu), every command from the command table with its one-line description, and Lua actions.
- Lua gains `grofe.action{ name, title, run, args? }` to register an action that shows in the palette and can be bound with `bind-key ... action <name>`. The existing `grofe.choose` and `grofe.input` stay the way an action asks questions.
- Commands that need arguments open the `prefix :` prompt pre-filled with the command and a trailing space, with Tab completion as today; commands that need none run at once.
- A command row's description is the `desc` of the first default binding that runs that verb; with none, the tmux usage is shown dim and is not searched.
- Default binding `prefix C-Space`; free in grofe's defaults today.

## Acceptance criteria

- `prefix C-Space` opens the palette with the filter field focused and the cursor in it; typing filters immediately with no extra key.
- Each row shows title, a source tag (`key`, `cmd`, `action`) and, for bound rows, the key (`prefix z`).
- Matched characters are highlighted; rows sort by match score, ties in source order (bindings, actions, commands).
- With an empty filter, rows show the 10 most recently run palette entries first, then everything else.
- Enter runs the selected row: a binding runs its command, an action runs its Lua function, a command without required arguments runs, a command with required arguments opens the prompt pre-filled.
- Up and Down, C-p and C-n, and the mouse wheel move the selection; Esc or `C-g` closes it without running anything.
- A binding row and a command row that run the same command are shown once, as the binding.
- `command-palette -T <table>` limits the rows to bindings of one key table.
- `grofe.action{ name = "deploy", title = "Deploy staging", run = function() ... end }` makes `Deploy staging` appear in the palette tagged `action`; `bind-key D action deploy` runs it.
- An action that errors shows the error in the message line (`show-messages`) and the palette closes.
- The palette honours the existing list styles and frame options, and the key menu's footer mentions `C-Space palette`.
- The book's keys page and lua page describe the palette and `grofe.action`.

## Edge cases

- Empty filter result: one dim row `no match`; Enter does nothing.
- 2000+ rows (large plugin setups): opening and each keystroke stay under 16 ms on the CI runner (measured in a test with 5000 synthetic rows).
- Filter with unicode (`ü`, CJK) matches case-insensitively and highlights the right cells.
- Very long titles are cut with `…` at the frame width; the key column never wraps.
- Terminal narrower than 40 columns: the palette uses the full width.
- `grofe.action` with a duplicate name: the later one replaces the earlier, with a message.
- `grofe.action` with no `title`: the name is shown.
- Palette opened while another overlay (key menu, picker) is open: the other closes first.
- Two clients open the palette at once: each has its own filter and selection.

## Test list

- unit `palette_rows_sources`: rows from a fixture of 2 bindings, 2 commands, 1 action, tags right.
- unit `palette_dedup_binding_command`: `bind z resize-pane -Z` hides the duplicate `resize-pane -Z` command row (only exact argv matches dedup).
- unit `palette_recent_first`: run two entries, empty filter lists them first, newest first.
- unit `palette_command_needs_args`: `rename-window` opens the prompt with `rename-window `.
- unit `palette_unicode_filter`: `grüß` matches `Grüße`, highlights correct positions.
- unit `palette_perf_5000_rows`: filter over 5000 rows under 16 ms (release-mode bench threshold, debug skip documented).
- integration `palette_opens_and_runs` (tests/palette.rs): send `C-b C-Space`, type `zoom`, Enter, pane is zoomed.
- integration `palette_esc_runs_nothing`.
- integration `lua_action_in_palette`: config defines an action that sets `@ran`, run it from the palette, option set.
- integration `lua_action_bind`: `bind-key D action deploy` runs it.
- integration `lua_action_error_message`: erroring action shows its message.
- golden `palette_render`: render with filter `spl` matches the golden.

## Out of scope

- Multi-select and preview panes in the palette (the chooser has preview; the palette does not need it yet).
- Searching window, session or pane names (that is `choose-tree` and `find-window`).
- Changing the key menu.
