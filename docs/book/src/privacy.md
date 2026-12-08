# Privacy

grofe sends nothing over the network unless you ask it to. It has no telemetry,
no analytics, no crash reporting, no account and no licence check, and it does
not check for updates.

This page was audited at commit `1cbab846`. The next audit starts from the
diff since that commit: `rg -n 'TcpStream|UdpSocket|connect\(|ssh|curl|http|git' src/`.

## What grofe can connect to

Every outbound connection grofe can make, and what triggers it:

| Connection | Trigger | Where |
|---|---|---|
| `ssh` to the host | `grofe -r host`, or a machine added in the machines panel. Your `ssh` and your ssh config are used; set `GROFE_SSH` to use another program. | `src/remote/ssh.rs:194` |
| `curl` to the release server (GitHub releases by default) | `grofe -r host` when the host has no matching grofe, or `--install` asks for one. The archive is checked against `SHA256SUMS`. A host that already has grofe makes no download. `--release-url` changes the server. | `src/remote/bootstrap.rs:108`, `:356` |
| UDP (QUIC) to the host | A roaming remote session, after the ssh login has handed over a pinned certificate. It carries the same session as ssh and falls back to ssh. | `src/remote/quic.rs:456` |
| `git clone` and `git fetch` of a pack's source | `grofe pack install` and `grofe pack update`, for packs whose source is a git URL. | `src/pack/git.rs:84`, `:97`, `:140` |
| Your browser or opener | A program in a pane runs `$BROWSER` or `grofe open` with a URL. grofe hands the URL to `open`, `xdg-open` or your `$BROWSER` on your local machine, and only for `http`, `https` and `file` URLs. It does not fetch the URL. | `src/open.rs:125` |
| Port forwards | A program in a remote pane listens on a port and `remote-forward-ports` is `ask` (you confirm) or `auto` (starts without a prompt). grofe listens on loopback only on your machine, and each connection to it reaches the remote's own local port through the proxy, carried over ssh or QUIC. | `src/remote/forward.rs:608`, `src/remote/forward/ports.rs:59`, `src/remote/proxy.rs:108` |

In local sessions the grofe client and server use a local Unix socket
(`src/main.rs:1402`), not the network.

## Not covered

- Programs you run in panes, including coding agents, shells, `ssh` typed by
  hand and anything they download. grofe does not read or change their traffic.
- Your own Lua scripts, plugins and notification commands: they run commands
  you wrote, and those may use the network.
- ssh, curl and git themselves, which follow their own configuration.
