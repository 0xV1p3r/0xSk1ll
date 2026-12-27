# Harnesses have kinds, and presets have instances

Status: accepted and implemented: preset instances, kinds, matching Rules by
kind, and offering the instances environment variables point at. Amended:
the engine, not its clients, derives candidates and instances (see
Consequences).

Some tools run with another config directory, for a second account:
Claude Code with `CLAUDE_CONFIG_DIR`, Codex with `CODEX_HOME`, Copilot with
`COPILOT_HOME`. Each built-in preset had one fixed home, so a second directory
could only be a custom harness with paths copied by hand. That harness missed
the Rules routed to the tool (`harnesses: [claude]` compared names), pinned
paths the preset's defaults could no longer change, and showed as custom.

A preset's paths are relative to its home. A `machine.toml` entry with
`preset = "<preset>"` and `home = "<dir>"` is an instance of that preset: it
gets the preset's settings under `home`, derived when the file is read, and
any key it sets overrides them as on the preset's own entry. `home` alone on
a preset's entry moves that preset. Every effective Harness has a **kind**:
the preset it is or is an instance of, none for a custom one. A Rule's
`harnesses:` matches a Harness's name or its kind, with no syntax of its own.

## Considered Options

- Custom harnesses with a `kind` key: the kind would match Rules, but the
  paths would still be copied, and pinned.
- A `harnesses: [kind:claude]` syntax for Rules: explicit, but every Rule
  routed to a tool would need rewriting to reach its second directory, and
  a tool named once in a Rule is meant whichever directory it runs from.
- Detecting instances by globbing for `~/.claude*`: such directories are
  often backups or other tools' data, and syncing into them unasked breaks
  the rule that an upgrade never starts writing somewhere new.

## Consequences

- An instance is synced into because its entry exists, an opt-in preset's
  too: the entry is the opt-in. A gemini instance includes gemini's opt-in
  skills directory unless it sets `skills = ""`.
- `preset` must name a preset, and only its own on a preset's entry; `home`
  needs a preset. Both are checked when `machine.toml` is read. `home`
  follows the path rules of the other paths, and the overlap checks see an
  instance's derived locations, so two instances can't share a directory.
- Renaming a preset or an instance keeps its kind: the new entry is
  `preset = "<kind>"` (with `home` when it isn't the preset's), so the Rules
  that reached it still do, and the rename doesn't report them.
- A Machine reports each Harness with its kind, and the local API's Harness
  carries `kind` and `home`. The wire format changed without a protocol
  bump, while sk1ll is pre-stable and has no other users.
- Instances are found by hand (`sk1ll harnesses add --preset --home`) and
  from the environment variables above; never by globbing directories. The
  daemon runs as a user service without the shell's environment, so the
  process that has it reads it: the client (the CLI, the GUI's Tauri side)
  reads the variables and sends the pairs, with `~` expanded against its
  own home (the daemon's may differ), to the engine, which derives the
  candidates (`POST /harnesses/candidates`, core's `machine::candidates`)
  and keeps each one's absolute path, also in its own home: a `~/` would
  follow the home of whichever engine reads `machine.toml` later, while the
  client meant a directory. A `~/` the user types (`add --home`, the GUI's
  folder field) stays, meaning the engine's home. Adding one is a harness change through the
  engine, which stays the only writer of `machine.toml`
  ([ADR 0008](0008-cli-is-a-client-of-the-engine.md)), and `add --preset
  --home` is an `add` change the engine derives from `machine.toml`, as is
  the GUI's instance dialog, whose suggested name the engine gives too
  (`POST /harnesses/instance`). A new instance starts from its preset as
  the Machine has it: a path inside the preset's home (compared where both
  lead, so `~/` and absolute spellings agree) moves to the instance's with
  its format, one outside it is the preset's layout there with the preset's
  format; the mode is inherited. During first-run
  setup the client sends the pairs to `POST /setup/candidates/adopt` before
  setup ends, with the candidates the user kept, by variable and the home
  shown (not by name, which a concurrent change can move to another
  directory); unattended setup (`sk1ll init`, `clone`) asks for every
  eligible one instead. The engine derives them again, resolving overlaps
  among the selected ones only (a declined one claims nothing), refuses the
  whole request while a Harness rename is pending, adds only the
  selected ones under a name still free in the `machine.toml` it writes,
  and reports each as added, declined (not kept), skipped for what it
  overlaps, or refused with the reason, such as no longer being derived as
  reviewed (`sk1ll init` without a daemon through the engine it runs in its
  own process, once that holds the machine lock);
  anywhere else a candidate is only listed until enabled, so an upgrade, or
  a variable set later, never starts syncing somewhere new.
- A candidate is offered under its directory's name; the user can't pick
  another in `enable`, but can `add` the same home under any name. One rule,
  core's, names a candidate and the instance the GUI suggests for a folder.
- Amended: the CLI and the GUI first derived candidates and instances
  themselves, with copies of the naming and rehoming rules that came to
  disagree (the GUI named `~/.Claude Work` `claude_work`, core
  `claude-work`), and the CLI read `machine.toml` itself to derive what
  `add --preset --home` writes. Behind the engine there is one copy, and
  the local API's version went up for the endpoints this replaced.
