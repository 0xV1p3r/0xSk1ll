#!/usr/bin/env bash
# Two isolated, linked Machines (alpha and beta), each with a real Daemon, and
# optionally a bare repo as alpha's backup. No command runs with the real HOME.
#   scripts/dev-machines.sh [--backup] [--gui] [-- command...]
set -euo pipefail
backup=false gui=false
while [[ ${1:-} == --backup || ${1:-} == --gui ]]; do
  if [[ $1 == --backup ]]; then backup=true; else gui=true; fi
  shift
done
if [[ $# -gt 0 && $1 != -- ]]; then
  echo "usage: scripts/dev-machines.sh [--backup] [--gui] [-- command...]" >&2
  exit 2
fi
set +m
umask 077
project_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$project_root"
# Keep build-tool caches available when the optional GUI gets an isolated HOME.
toolchain_cargo_home=${CARGO_HOME:-$HOME/.cargo}
toolchain_rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
cargo build -p sk1ll-cli
sk1ll=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/debug/sk1ll
dev_dir=$(mktemp -d "${TMPDIR:-/tmp}/sk1ll-dev.XXXXXXXX")
sessions=()
cleanup() {
  trap - EXIT
  trap '' INT TERM
  # Git creates its own process groups. All of them still belong to the
  # Daemon's session, so signal sessions rather than only the launch group.
  local IFS=, pid
  if (( ${#sessions[@]} )); then
    pkill -TERM -s "${sessions[*]}" 2>/dev/null || true
    # Charge process scans against the same five seconds as the sleeps.
    python3 - "${sessions[*]}" <<'PYTHON' || true
import subprocess, sys, time

deadline = time.monotonic() + 5
while time.monotonic() < deadline:
    states = subprocess.run(["ps", "-s", sys.argv[1], "-o", "stat="], capture_output=True).stdout.split()
    if all(state.startswith(b"Z") for state in states):
        break
    time.sleep(0.1)
PYTHON
    pkill -KILL -s "${sessions[*]}" 2>/dev/null || true
    for pid in "${sessions[@]}"; do wait "$pid" 2>/dev/null || true; done
  fi
  rm -rf -- "$dev_dir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
machine_env() {
  local background=false
  if [[ ${1:-} == --background ]]; then background=true; shift; fi
  local machine=$1
  shift
  local machine_home="$dev_dir/$machine"
  local isolated=(env -i PATH="$PATH" HOME="$machine_home" \
    XDG_CONFIG_HOME="$machine_home/config" XDG_CACHE_HOME="$machine_home/cache" \
    XDG_DATA_HOME="$machine_home/data" XDG_RUNTIME_DIR="$machine_home/run" \
    SK1LL_MACHINE_CONFIG="$machine_home/config/sk1ll/machine.toml" \
    SK1LL_DAEMON_SOCKET="$machine_home/run/sk1ll/daemon.sock" \
    SK1LL_REPO="$machine_home/skills" SK1LL_SSH="$machine_home/ssh" SK1LL_TAILSCALE="$machine_home/tailscale" \
    SK1LL_NO_UPDATE_CHECK=1 SK1LL_NOTIFICATIONS=0 \
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 \
    RUST_LOG=info)
  if $background; then
    setsid "${isolated[@]}" "$@" &
    sessions+=("$!")
  else
    "${isolated[@]}" "$@"
  fi
}
for machine in alpha beta gui; do
  mkdir -p "$dev_dir/$machine"/{config/sk1ll,cache,data,run,.claude,.codex}
done
# Use absolute, isolated Harness paths as well as isolated HOME/XDG directories.
for machine in alpha beta; do
  cat > "$dev_dir/$machine/config/sk1ll/machine.toml" <<CONFIG
id = "$machine"
[harnesses.claude]
skills = "$dev_dir/$machine/.claude/skills"
instructions = "$dev_dir/$machine/.claude/rules"
[harnesses.codex]
skills = "$dev_dir/$machine/.codex/skills"
instructions = "$dev_dir/$machine/.codex/AGENTS.md"
CONFIG
done
# Stands in for ssh: every destination is the other Machine, where the key may
# run nothing but `sk1ll peer serve`. The over_ssh test covers a real sshd.
other_machine() { if [[ $1 == alpha ]]; then echo beta; else echo alpha; fi; }
for machine in alpha beta; do
  other_home="$dev_dir/$(other_machine "$machine")"
  printf '#!/bin/sh\nexec env -i PATH=%q HOME=%q XDG_RUNTIME_DIR=%q SK1LL_DAEMON_SOCKET=%q %q peer serve\n' \
    "$PATH" "$other_home" "$other_home/run" "$other_home/run/sk1ll/daemon.sock" "$sk1ll" > "$dev_dir/$machine/ssh"
  chmod 700 "$dev_dir/$machine/ssh"
done
wait_for() {
  local attempts=0
  until "$@"; do
    attempts=$((attempts + 1))
    if ((attempts >= 150)); then
      printf 'Timed out waiting for: %s\nLogs in %s\n' "$*" "$dev_dir" >&2
      cat "$dev_dir"/*.log >&2
      return 1
    fi
    sleep 0.2
  done
}
alpha() { machine_env alpha "$sk1ll" "$@" >> "$dev_dir/setup.log" 2>&1; }
beta() { machine_env beta "$sk1ll" "$@" >> "$dev_dir/setup.log" 2>&1; }
setup_failed() { cat "$dev_dir"/*.log >&2; }
trap setup_failed ERR
# Alpha starts with a repo, beta with none: linking gives beta alpha's.
alpha init "$dev_dir/alpha/skills"
for machine in alpha beta; do
  machine_env --background "$machine" "$sk1ll" daemon > "$dev_dir/$machine.log" 2>&1
  wait_for curl --silent --fail --output /dev/null --unix-socket "$dev_dir/$machine/run/sk1ll/daemon.sock" http://localhost/status
done
mkdir -p "$dev_dir/alpha/skills/personal/"{git-review,release-notes} "$dev_dir/alpha/skills/instructions"
cat > "$dev_dir/alpha/skills/personal/git-review/SKILL.md" <<'SKILL'
---
name: git-review
description: Review a change for correctness and missing tests
---
Read the diff and identify concrete bugs before suggesting style changes.
SKILL
cat > "$dev_dir/alpha/skills/personal/release-notes/SKILL.md" <<'SKILL'
---
name: release-notes
description: Write concise release notes from a diff
---
Describe changes that matter to people using the app.
SKILL
printf 'Use focused commits with clear messages.\n' > "$dev_dir/alpha/skills/instructions/git.md"
alpha commit skill:git-review skill:release-notes rule:git -m "Seed the development Machines"
# Link them as a user does: ask on one, agree on the other, review its Harnesses.
alpha peer add beta --yes
wait_for beta peer accept alpha --yes
wait_for beta harnesses confirm --yes
beta peer allow alpha
for machine in alpha beta; do
  "$machine" assign codex --all off
  "$machine" assign codex rule git on
done
wait_for test -e "$dev_dir/beta/.claude/skills/git-review/SKILL.md"
if $backup; then
  git init --quiet --bare --initial-branch=main "$dev_dir/backup.git"
  alpha backup set "$dev_dir/backup.git"
  alpha backup auto on
  wait_for git --git-dir="$dev_dir/backup.git" rev-parse --quiet --verify refs/heads/main > /dev/null
fi
printf '\nAdd a second pass for error handling.\n' >> "$dev_dir/alpha/skills/personal/git-review/SKILL.md"
mkdir -p "$dev_dir/alpha/skills/personal/local-only"
printf '%s\n' '---' 'name: local-only' 'description: A Skill private to this Machine until Commit' '---' 'Draft work.' \
  > "$dev_dir/alpha/skills/personal/local-only/SKILL.md"
trap - ERR
# Editors opened from the GUI get the real HOME and XDG dirs back so they keep the user's settings.
editor_env=()
for var in HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME XDG_STATE_HOME; do
  editor_env+=("SK1LL_EDITOR_$var=${!var:-}")
done
gui_env() {
  env "${editor_env[@]}" HOME="$dev_dir/gui" XDG_CONFIG_HOME="$dev_dir/gui/config" \
    XDG_CACHE_HOME="$dev_dir/gui/cache" XDG_DATA_HOME="$dev_dir/gui/data" \
    CARGO_HOME="$toolchain_cargo_home" RUSTUP_HOME="$toolchain_rustup_home" "$@"
}
# Printed and exported for the optional app command, never changes the real HOME.
alpha_socket="$dev_dir/alpha/run/sk1ll/daemon.sock"
export SK1LL_DAEMON_SOCKET="$alpha_socket"
printf '\nDevelopment Machines ready\nFiles and logs: %s\n\n' "$dev_dir"
printf 'The app shows alpha. For beta, use SK1LL_DAEMON_SOCKET=%q\n' "$dev_dir/beta/run/sk1ll/daemon.sock"
printf 'In another terminal:\n  cd %q\n  SK1LL_DAEMON_SOCKET=%q pnpm tauri dev\n\n' "$project_root/crates/sk1ll-gui/ui" "$alpha_socket"
printf 'Or pass --gui to this script to launch the GUI now. Ctrl-C stops both and deletes their files.\n'
if $gui; then
  (cd "$project_root/crates/sk1ll-gui/ui" && exec setsid env "${editor_env[@]}" HOME="$dev_dir/gui" XDG_CONFIG_HOME="$dev_dir/gui/config" \
    XDG_CACHE_HOME="$dev_dir/gui/cache" XDG_DATA_HOME="$dev_dir/gui/data" \
    CARGO_HOME="$toolchain_cargo_home" RUSTUP_HOME="$toolchain_rustup_home" pnpm tauri dev) &
  sessions+=("$!")
fi
# Tests may pass an explicit command, e.g. scripts/dev-machines.sh -- target/debug/sk1ll-gui.
if [[ ${1:-} == -- ]]; then
  shift
  gui_env "$@"
else
  wait "${sessions[0]}"
fi
