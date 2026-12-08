# Privacy page and positioning

## Goal

- Anyone weighing grofe against a closed alternative sees in one page what grofe sends over the network (nothing, unless you ask), and the README says so in one line.

## Decisions

- Docs only; no behaviour change. Every claim is checked against the code before it is written.
- Shape follows Rex's privacy page: what is never collected, then every outbound connection grofe can make and what triggers it.

## Acceptance criteria

- The book gains a privacy page (book source `privacy.md`), linked from SUMMARY.md and the README.
- It states: no telemetry, no analytics, no crash reporting, no account or licence checks.
- It lists every outbound connection grofe can make, each with its trigger, found by an audit of the code (at least: `grofe -r host` ssh and the remote install of grofe on that host, any update or release check if one exists, pack/plugin installs from a URL, open-url handing a URL to the local browser). If the audit finds one not in this list, it is documented, not hidden.
- It says programs run inside grofe are not covered.
- README's opening bullets gain one line: free and open source (Apache-2.0), no account, nothing phones home.
- The page states the commit it was audited at, so the next audit knows where to start.

## Edge cases

- An outbound connection that only happens in CI or tests is not listed.
- A feature that can reach the network only when a user's own Lua script calls `grofe.system` is described as "your scripts", not listed per call.

## Test list

- e2e `docs_links` (existing book link check in CI): privacy page reachable from SUMMARY and README, no broken links.
- manual `audit_outbound`: `rg -n 'TcpStream|connect\(|ssh|curl|http' src/` reviewed, every hit either listed or justified in the PR body.

## Out of scope

- A website redesign or comparison table with Rex.
