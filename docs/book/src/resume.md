# Resume

After a restart grofe brings a pane back running what it ran, when you allow it. A program says
how to resume it (OSC 7577, Program Resume Protocol 0.6), and your `[resume]` rules decide
whether grofe runs that. A refused or failed resume leaves a shell in the pane's saved directory.

## The protocol

- Each pane's first process gets its own `OSC7577_TOKEN` (32 random characters).
- A program reports with `ESC ] 7577 ; pid=P:time=T:argv=A:cwd=C:mac=M ST`.
  `argv` is comma separated base64 words, `cwd` is base64, `T` is Unix seconds.
- `M` is the SHA-256 hex of everything before `:mac=`, a colon and the token.
- `clear=1` instead of `argv` removes the program's record.
- A wrong mac, a time more than 60 s off, or a repeated `pid` and `time` is ignored. A report
  with a good mac but broken grammar removes that pid's record.
- The record belongs to the reporting process and goes when it exits.
- A server running as root ignores reports unless `resume.allow-root = true`.

## Rules

```toml
[resume]
defaults = true                  # built-in rules for claude, codex and opencode

[resume.trust.lazygit]
command = ["lazygit"]            # argv[0] name, or an absolute path

[resume.trust.nvim]
command = ["nvim"]
dir = ["~/code", "~/personal"]   # only when the cwd is under one of these

[resume.trust.codex]
enabled = false                  # removes a built-in rule
```

- `command` matches the bare name or the basename of an absolute argv[0]; it defaults to the
  rule's name. `dir` may be a string or a list; `~` is the home of the user the server runs as.
- `[agents.kinds.<name>] resume = "..."` still works, becomes a rule and warns once.
- Rules are not per flag: a rule allows the program, with the arguments it reported.

## Debugging

- `grofe agent explain <pane>` ends with a `resume:` line: `allowed by rule <name>`, or
  `refused: no rule`, `refused: dir`, `refused: bad grammar`, `report ignored: bad mac`.
- `#{pane_resume}` shows the argv grofe would restore.
