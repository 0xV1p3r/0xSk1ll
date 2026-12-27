# Agent guide: 0xSk1ll

Read [GLOSSARY.md](GLOSSARY.md) for the terms, [docs/development.md](docs/development.md) for crate boundaries and the testing rules, and [docs/adr/](docs/adr/) before you change anything architectural.

## Commands

Run `just` to list them. `just setup` prepares a fresh worktree.

| Command | Checks |
|---|---|
| `just check` | Version agreement, UI `tsc` + eslint, fmt, clippy `--all-features -D warnings`, failpoints kept out of normal builds |
| `just test` | UI flow tests, then the whole Rust suite with HOME pointed at an empty dir. It fails if any test writes there |
| `just test-machines` | Two linked daemons and an optional backup, end to end |
| `just verify` | Everything in CI's `check` job |
| `just visual` | Screenshots of every `?mock=` scenario in light and dark mode, saved to `target/shots/` |
| `just dev` | Two isolated, linked Machines you can poke at by hand |

Run `just verify` before you say a change is done. For GUI changes, also run `just visual` and look at the screenshots of the scenarios you touched.

## Rules (from docs/development.md)

- **No test may write under the real home directory.** Use `sk1ll_testkit::Home::enter` and the testkit fixtures. `just test` enforces this.
- After an intended local API change, rerun `cargo test -p sk1ll-gui --test api_contract` with `SK1LL_BLESS=1` and review the diff to `crates/sk1ll-gui/contract/*.json`.
- Prefer adding a row to an existing failpoint sweep or table test over writing a one-off test.
- After you change a workflow's `uses:`, regenerate `.github/workflows/actions.lock` (`gh actions-lock`).
- Never push tags or run the release workflow.

## Reporting

End with a verification block that lists each check as PASS, FAIL, SKIP (and why), or NOT RUN.
