# Agent and developer entry points. `just` lists them. CI (.github/workflows/ci.yml) and
# docs/development.md are the spec.

set shell := ["bash", "-euo", "pipefail", "-c"]

ui := "crates/sk1ll-gui/ui"

default:
    @just --list

# Check tools, versions and paths
doctor:
    #!/usr/bin/env bash
    set -u; fail=0
    for t in cargo pnpm node python3 git google-chrome; do
      command -v "$t" >/dev/null && echo "ok    $t" || { echo "MISS  $t"; fail=1; }
    done
    rustup show active-toolchain 2>/dev/null | grep -q '^1.100' && echo "ok    rust 1.100 (rust-toolchain.toml)" || echo "WARN  rust toolchain is not 1.100"
    [[ -x /usr/sbin/sshd ]] && echo "ok    sshd" || echo "WARN  /usr/sbin/sshd missing (the over_ssh test needs it)"
    exit $fail

# Prepare a fresh worktree
setup:
    rustup toolchain install
    pnpm -C {{ui}} install --frozen-lockfile
    just doctor

# Two isolated, linked Machines, each with its own Daemon (never touches your real HOME).
# `just dev --backup` adds a local bare repo as backup, `--gui` opens the app
dev *args:
    scripts/dev-machines.sh {{args}}

# UI dev server against the mock Daemon: open http://127.0.0.1:1420/?mock=default
dev-ui:
    pnpm -C {{ui}} dev

# Versions, UI types + lint, fmt, clippy, failpoints guard (the GUI crate embeds ui/dist, so build it first)
check:
    scripts/check-version.sh
    pnpm -C {{ui}} exec tsc --noEmit
    pnpm -C {{ui}} lint
    [[ -d {{ui}}/dist ]] || pnpm -C {{ui}} build
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
    tree=$(cargo tree --locked --workspace -e features,normal -i sk1ll-core) && ! grep failpoints <<< "$tree"

# UI flow tests + Rust tests, failing if any test writes under HOME
test:
    pnpm -C {{ui}} test
    scripts/check-test-home.sh --locked

# Same isolation check on its own (pass cargo test args)
test-home *args:
    scripts/check-test-home.sh {{args}}

# Daemon / local API tests, including the router contract
test-daemon:
    HOME=$(mktemp -d) cargo test -p sk1ll-daemon --all-features --locked

# The two dev Machines end to end, all cases (CI: Dev machines, which skips the slow ones on unrelated PRs)
test-machines:
    cargo build -p sk1ll-cli --locked
    python3 crates/sk1ll-gui/tests/test_dev_machines.py

build:
    pnpm -C {{ui}} build
    cargo build --workspace --locked

# Screenshots of every mock scenario, light + dark (default out: target/shots)
visual *args:
    node scripts/shots.mjs {{args}}

# Same as CI's check job (actions-lock needs network + gh: just check-actions)
verify: check test build test-machines

check-actions:
    gh actions-lock --verify

verify-full: verify visual check-actions
