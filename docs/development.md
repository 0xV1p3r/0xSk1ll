# Development

## Crates

| Crate | Role |
|---|---|
| `sk1ll-core` | All repo, import, draft and sync logic, and the one git layer (`git`, its `plumbing`). It prints nothing, and its public types are `Serialize`. |
| `sk1ll-cli` | The `sk1ll` binary, a `clap` client of the local API: of the running daemon, else of an engine it starts in its own process ([ADR 0008](adr/0008-cli-is-a-client-of-the-engine.md)) |
| `sk1ll-daemon` | The per-Machine daemon: its engine, local API (`local_api`), in-process engine (`local`), the client the CLI and GUI use (`client`), and the links to other Machines (`peers`) |
| `sk1ll-proto` | Types shared by the daemon, CLI and GUI, and by two daemons, with no I/O |
| `sk1ll-gui/src-tauri` | The desktop app, see [Desktop GUI](gui.md) |

`sync::plan` has no side effects. `sync::apply` checks the filesystem and the index entry again before it changes anything. Sync only modifies existing harness content that it owns.

- A skill symlink must resolve to the target recorded in the skills directory's `.sk1ll-state/index.json`.
- A copied skill's root `.sk1ll-placement` file must match the token and share an inode with its anchor in `.sk1ll-state/anchors/`.
- A rule file must share an inode with its recorded anchor in the rules directory's `.sk1ll-state/anchors/`.
- In block-format instructions, sync owns its marked block.

An existing skill symlink enters the index only when its canonical target is the repo skill currently assigned to that harness. Sync locks each managed directory while it recovers or writes placements. It records a pending placement or removal and the recovery entry before moving the incumbent. It validates the object that moved and publishes the replacement only at a vacant name. Recovery checks which object is at the destination and keeps the backup if a different object took its place. A read-only plan resolves pending ownership in memory. The index stores a full placement fingerprint, including directories and modes, separately from the source content hash. Recovery keeps a backup whose payload differs from that fingerprint or has no recorded placement.

The local API is declared once, in `sk1ll_daemon::local_api`: its wire types, and in `local_api::endpoints` one zero-sized type per endpoint with its method, route, what its URL carries (path parameters or a query), and its request and response types. The daemon's router registers each handler against its declaration, `Client::call::<E>` sends any of them (`client` keeps named methods only for endpoints many callers use, or that do more on the client side), and the GUI's pass-through Tauri commands send them by name. A new endpoint is one line in `endpoints`, one `.at(…)` in the router, and a command if the GUI needs it.

`recovery` owns the recovery area. Sync and pull set content aside through one guard, whose policy (a routine copy, sk1ll's own content, a pull's copy, unique content, an overwritten edit) is chosen when it begins. Everything else goes through `recovery`: `entries` lists each entry already classified (what set it aside, what it is to the user, where Adopt puts it), then `diff`, `adopt`, `discard` and `prune`; `groups`, `restore`, `discard_reviewed` and `export` act on several at once. What sets content aside begins an `Operation` first, so its entries form one group ([ADR 0016](adr/0016-recovery-operations.md)). `prune` takes the time, so tests step past the grace period without waiting; whoever runs it carries on if it fails.

`peers` has eight parts besides the links' states (`Stage`): `link` dials a link's destinations with SSH, pairs and says why a connection failed (`PeerProblem`), `direct` listens and dials without SSH once two Machines are linked ([ADR 0021](adr/0021-linked-machines-may-connect-directly.md)), `ssh` runs the user's SSH client and passes its questions on, `hostkey` has it trust a new host by the fingerprint the user saw, `key` installs the key dedicated to links, `tailnet` asks the local Tailscale client for destinations to suggest, `protocol` defines the messages (JSON lines over any byte stream), and `session` keeps a connected pair up to date. What to do with a commit another history has is decided in core from ancestry (`Repo::relation`), and every such commit is applied through the one `Repo::apply_incoming`, whether it came from a linked Machine, the backup or a merge.

## Two isolated dev Machines

`just dev` (`scripts/dev-machines.sh`) starts two linked Machines, alpha and beta, in a temporary directory, with sample skills, a rule and a local-only draft. It builds the CLI and gives each Machine its own daemon, `HOME`, XDG directories and git config. A small script stands in for `ssh`. It never reads or writes your real skills or harness directories.

```sh
scripts/dev-machines.sh            # prints the GUI command for alpha's socket
scripts/dev-machines.sh --gui      # also runs pnpm tauri dev
scripts/dev-machines.sh --backup   # gives alpha a local bare repo as automatic backup
```

Ctrl-C stops every process, git hooks included. It waits five seconds before sending SIGKILL, then deletes the directory. The script needs bash, curl, python3, git, setsid, ps and pkill.

## Checks

Unit tests pin only the contracts between public interfaces: the shared types (`crates/sk1ll-proto/tests/wire.rs`), the local API's JSON (below), and the files users and other components read: `machine.toml`, the skills repo's manifest and lock, the ownership index and placement markers, Item IDs. Everything else is tested through a real boundary, in each crate's `tests/`: core's public API on real temporary repos and git, the daemon's in-process engine (`sk1ll_daemon::local`) and its processes, several linked daemons with a pretend `ssh`, and pairs over a real, disposable `sshd`, with a forced command and with the bare environment native Tailscale SSH gives (`crates/sk1ll-daemon/tests/peers.rs`), backups as local bare repos, the CLI through the `sk1ll` binary. Crash recovery and races are simulations over failpoints: a sweep records the points an operation reaches, then crashes (or edits files) at each one in turn and checks that a fresh engine converges without losing anyone's edit. Prefer adding a row to such a sweep or table over a new one-off test.

```sh
cd crates/sk1ll-gui/ui
pnpm tsc --noEmit
pnpm lint
pnpm test
pnpm build           # needed before cargo, because the GUI embeds ui/dist
cd ../../..
cargo fmt --all --check
cargo build --workspace
cargo test --workspace --all-features   # or scripts/check-test-home.sh, as CI runs it
cargo clippy --workspace --all-targets --all-features -- -D warnings
python3 crates/sk1ll-gui/tests/test_dev_machines.py
```

`--all-features` turns on the `failpoints` feature of sk1ll-core (and of the daemon, which forwards to it): `sk1ll_core::failpoints` lets integration tests step into sync, pull and the daemon at named points, to edit files as a concurrent writer would or to crash there, and a build without the feature has none of it. Integration tests share their fixtures (isolated git, a seeded skills repo, `machine.toml` with presets off, an isolated HOME, restartable daemon processes) through the dev-only `sk1ll-testkit` crate.

The CLI's command tests run the `sk1ll` binary, each with its own `HOME` and XDG directories: every command runs the engine, which reconciles, and would otherwise find your own harnesses through the presets. No test reaches GitHub: the release notice of `sk1ll status` asks only when standard output is a terminal, and its test runs it on a pty with `SK1LL_RELEASE_URL` pointing at a local stub of GitHub's latest-release API.

No test may write under the real home directory: tests get temporary directories, and an in-process engine gets its HOME, state and cache directories and git environment from `sk1ll_testkit::Home::enter` (or `failpoints::dirs`). `scripts/check-test-home.sh` runs `cargo test --workspace` with `HOME` set to an empty directory and the XDG variables unset, and fails if anything appears there.

A few tests need a case-insensitive filesystem and return early elsewhere, such as restoring both sides of a case-only rename; on a case-sensitive filesystem only the pieces they are built from run (the respelling move, the alias check).

`the_router_serves_every_declared_endpoint` (`crates/sk1ll-daemon/tests/engine`) sends every declared endpoint to an in-process engine and fails when the router doesn't serve one.

The UI's tests (`ui/src/flows`) render the whole app in jsdom against the dev mock Daemon (`ui/src/dev/mock.ts`, the same one `?mock=<scenario>` runs in a browser) and drive it by roles and labels, one user flow per test. The local API's JSON is pinned in `crates/sk1ll-gui/contract/*.json`: `cargo test -p sk1ll-gui --test api_contract` fails when the Rust types serialize differently (after an intended change, rerun it with `SK1LL_BLESS=1` and review the diff), and `pnpm tsc --noEmit` fails when `ui/src/types.ts` no longer fits those files (`ui/src/apiContract.ts`).

The automated tests don't drive the desktop app. Test interactive GUI flows by hand against the dev Machines.

Time sync planning with `cargo test -p sk1ll-core sync_plan_no_change -- --ignored --nocapture`.

CI (`.github/workflows/ci.yml`) runs the same checks on Linux, plus `scripts/check-version.sh` and `gh actions-lock --verify`. The one difference is the dev Machines test: a PR always runs its Ctrl-C and command exit cases, but the SIGTERM and TERM-resistant hook cases only when it touches a path listed in the `Dev machines` step (the script and its test, process lifecycle and git code, workflows, dependencies). Pushes to `main` and local runs always run all four.

## Workflow actions

Workflows name actions by version tag, and `.github/workflows/actions.lock` pins each one, transitive ones included, to the commit that runs. After changing a workflow's `uses:`, regenerate the lockfile with the [`gh actions-lock`](https://github.com/github/gh-actions-lock) extension (`gh extension install github/gh-actions-lock`, then `gh actions-lock`) and commit both. Dependabot's action updates relock it themselves.

## Release

1. Set the version in `Cargo.toml`, `crates/sk1ll-gui/src-tauri/tauri.conf.json` and `crates/sk1ll-gui/ui/package.json`. Then run `cargo build` so `Cargo.lock` follows.
2. Date the version's section in `CHANGELOG.md`. Bump `PROTOCOL` in `sk1ll-daemon`'s `peers::protocol` or `API_VERSION` in its `local_api` if what two daemons say to each other or the local API changed incompatibly.
3. Run `scripts/check-version.sh vX.Y.Z` and the checks above, then tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.
4. `.github/workflows/release.yml` builds the Linux x86_64 and aarch64 archives and the Linux `.deb`. The `sign` job waits for your approval of the `release` environment, then signs the `.deb` for the app's updater. The workflow opens a draft release with `SHA256SUMS`, the changelog section, the `.deb.sig` and `latest.json`. A tag that isn't `vX.Y.Z` opens a pre-release. Review it and publish it.
5. A published stable release is what installed apps update to: they read `releases/latest/download/latest.json`, which skips drafts and pre-releases.

The workflow attests the build provenance of what it ships: `gh attestation verify <file> --repo 0xV1p3r/0xSk1ll`. 0.1.0 shipped while the repo was private, so it has no attestations.

### App updates

The release `.deb` carries the updater config in `crates/sk1ll-gui/src-tauri/tauri.release.conf.json`: the minisign public key and the `latest.json` endpoint. `scripts/check-version.sh` checks both. The private key is the `TAURI_SIGNING_PRIVATE_KEY` secret of the `release` environment and has no password. Only the `sign` job sees it, and that job runs nothing but the Tauri CLI. Losing the key means installed apps can't update any more. A new key ships in a release that the old key signed.

To build a signed `.deb` locally, set `TAURI_SIGNING_PRIVATE_KEY` to the key (or its path) and run the build from [Build](gui.md#build). Without it, add `--config '{"bundle":{"createUpdaterArtifacts":false}}'`.

### Repository settings

These live on GitHub, not in the repo. To recreate them, use `gh api` with the same values:

- Ruleset **Protect main** (`~DEFAULT_BRANCH`, no bypass): no deletion, no force-push, and the `check` and `actions-lock` checks from GitHub Actions must pass.
- Ruleset **Release tags** (`refs/tags/v*`, repository admins bypass): no creation, update, deletion or force-push. Only an admin can push a release tag.
- Environment **release**: deployable from `v*` tags only, with the owner as required reviewer. It holds `TAURI_SIGNING_PRIVATE_KEY`.
- Security: private vulnerability reporting (which `SECURITY.md` links to), secret scanning with push protection, and Dependabot alerts and security updates are on.

Builds read the commit for `--version` from git, or from `SK1LL_COMMIT` where there is no `.git`. The toolchain is pinned in `rust-toolchain.toml`.

## Check on a real tailnet

No test uses a real tailnet. Before a release that changes how Machines connect, try it by hand between two Machines, once with OpenSSH over Tailscale and once with Tailscale SSH and an `accept` rule:

1. `sk1ll peer tailnet` lists the other Machine, and says right whether it runs Tailscale SSH. `sk1ll peer check <magicdns name>` passes every step, then link the two and commit on each.
2. Restart both Machines without logging in on the one connected to (it needs lingering). The link comes back.
3. Suspend one for some minutes, or run `tailscale down` and `tailscale up`. The link comes back within about three minutes.
4. With a `check` rule instead, `sk1ll peer check` names the policy as the reason.
5. Add the other Machine's LAN address and prefer it. Leave that network: the link moves to the tailnet. Come back: `sk1ll peer check` moves it to the LAN address.
6. `sk1ll peer listen <tailscale address>` on one, `sk1ll peer add sk1ll://<address>` on the other. `loginctl list-sessions` on the first lists no session for the link. Restart it: it listens again once Tailscale is up.

## Docs

Domain terms are defined in [GLOSSARY.md](../GLOSSARY.md). Use them as written there, including the words to avoid. Record design decisions in [docs/adr/](adr/).

## Open questions

- Imported instruction sets, vendored and locked like skills.
- Per-harness frontmatter transforms in copy mode, for harness quirks.
