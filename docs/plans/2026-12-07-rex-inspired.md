# Plan: Rex-inspired features

## Goal

- Ship the six Rex-inspired items as eight small PRs across grofe, canopy and athome, highest value first, at most two builds running at once.

## Specs

| # | Repo | Spec | Size |
|---|---|---|---|
| S1 | grofe | docs/specs/2026-12-07-program-status.md | small: extend one parser, sidebar rows |
| S2 | grofe | docs/specs/2026-12-07-run-wait-skill.md | medium: four verbs, label lookup, exit waiter, skill file |
| S3 | grofe | docs/specs/2026-12-07-command-palette.md | medium: new overlay on the list widget, `grofe.action` |
| S4 | grofe | docs/specs/2026-12-07-program-resume.md | large: OSC 7577, token, rules table, migration |
| S5 | grofe | docs/specs/2026-12-07-remote-clipboard.md | small: client clipboard command, tests |
| S6 | grofe | docs/specs/2026-12-07-privacy-and-positioning.md | docs |
| S7 | canopy | docs/specs/2026-12-07-resume-rules.md (canopy repo) | medium |
| S8 | athome | docs/superpowers/specs/2026-12-07-sessions-privacy-skill-design.md (athome repo) | small |

## Order and edges

```mermaid
flowchart LR
  S1[S1 status 0.4]
  S3[S3 palette]
  S2[S2 run/wait/skill]
  S6[S6 privacy]
  S4[S4 resume 7577 + rules]
  S5[S5 clipboard]
  R[grofe release]
  S7[S7 canopy rules]
  S8[S8 athome]
  S1 --> S4
  S4 --> S7
  S2 --> R
  S4 --> R
  R --> S8
```

- Wave 1: S1 and S3 in parallel (agents store vs key menu and Lua; no shared files except the book SUMMARY, which S3 owns).
- Wave 2: S2 and S6 in parallel.
- Wave 3: S4 alone (touches agents, snapshot, config, restore; it reuses S1's record store, hence the edge).
- Wave 4: S5 and S7 in parallel (different repos).
- Then a grofe release (rolled up, user asks for it), then S8 pins it.
- Edges are real execution dependencies only: S4's tests run S1's record store; S7 copies S4's rule vocabulary; S8's script calls `grofe agent setup --skill` from S2 in a released grofe.

## Per spec

- Each spec runs the lifecycle chain on its own: worktree `wt switch --create <type>/<topic> --base origin/main --no-cd`, failing tests from the spec's test list by `lifecycle:test-writer`, implementers through `superlite:subagent-driven-development` with a machine plan written at build time, fresh `lifecycle:reviewer` rounds, CI green, merge, verify on main.
- Ruling: one roadmap plan here instead of eight machine plans now, because each machine plan depends on what the earlier waves land - cost if wrong: a later plan reshapes an interface an earlier PR fixed, caught by its review.
- Implementers follow grofe's CLAUDE.md (`just check`, the book updated in the same PR) and the user's refactor-before-commit rule.
- Machine load: at most two builds at once, one test run at a time (`scripts/ci-local.sh` only on the final head).

## Done means

- Every acceptance criterion in each spec has a passing test named in its test list, on main.
- The book documents each user-visible change.
- canopy and athome PRs merged with their CI green on Linux and macOS.
