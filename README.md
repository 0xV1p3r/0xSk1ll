<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/wordmark-dark.svg">
    <img src="assets/branding/wordmark-light.svg" alt="0xSk1ll" width="360">
  </picture>
</p>

<p align="center">
  <strong>One Git repo for your coding agents’ skills and instructions.</strong>
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#quick-start">Quick start</a> · <a href="docs/cli.md">CLI reference</a> · <a href="docs/fleet.md">Self-hosting</a>
</p>

Write a code review skill once and use it in both Claude Code and Codex. Keep your deployment skill in Codex on your workstation. **0xSk1ll** lets you choose which skills and rules each tool gets on each machine.

Use the Linux desktop app or the `sk1ll` CLI. Everything runs locally on one machine. To sync several machines, you can [host your own server](docs/fleet.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/library-dark.png">
  <img src="assets/library-light.png" alt="The Library shows code-review enabled in Claude Code and Codex, and deploy enabled only in Codex.">
</picture>

## Install

You need **Linux** and **Git 2.40 or newer** on your `PATH`. Choose a [release download](https://github.com/0xV1p3r/0xSk1ll/releases/latest) for your machine.

| Linux system | Download | Includes |
| --- | --- | --- |
| Debian or Ubuntu (x86_64) | `0xSk1ll_<version>_amd64.deb` | Desktop app and CLI |
| x86_64 | `sk1ll-<version>-x86_64-linux.tar.gz` | Desktop app, CLI and server |
| ARM64 | `sk1ll-<version>-aarch64-linux.tar.gz` | CLI and server |

Download `SHA256SUMS` to the same directory and run `sha256sum --check --ignore-missing SHA256SUMS` to verify the package.

- **Debian package** — Run `sudo apt install ./0xSk1ll_<version>_amd64.deb` with the downloaded filename.
- **Archive** — Extract it and copy the binaries you want to `~/.local/bin`. The desktop app needs GTK 3 and WebKitGTK 4.1.
- **CLI from source** — Run `cargo install --path crates/sk1ll-cli` from this checkout.

## Quick start

Open the desktop app or run `sk1ll setup`. Choose a standalone repo, select your tools and start the background daemon.

### Share a rule across tools

A **rule** is a Markdown file with instructions for your agents. Create one for commit messages and open it in your editor.

```sh
sk1ll new rule commits
sk1ll edit commits
```

Below the closing `---`, add **Use Conventional Commits.** Save and close the editor, then run `sk1ll status`.

With Claude Code and Codex enabled, the daemon writes the same rule to two places.

| Tool | Where the rule appears |
| --- | --- |
| Claude Code | A separate file at `~/.claude/rules/commits.md` |
| Codex | A managed block in `~/.codex/AGENTS.md` |

Edit the rule with `sk1ll edit commits` to update both. If you edit the managed block directly, 0xSk1ll leaves your change in place and reports it in `sk1ll conflicts`.

### Add a skill

A **skill** is a folder containing a `SKILL.md` file. Write your own with `sk1ll new skill code-review`, or add one from GitHub. This [example skill](skills/sk1ll/SKILL.md) teaches your agents to manage skills and rules with the CLI.

```sh
sk1ll add https://github.com/0xV1p3r/0xSk1ll/tree/main/skills/sk1ll
sk1ll list
```

Imports are pinned to a Git commit. Preview upstream changes with `sk1ll update <name> --dry-run` and apply them with `sk1ll update <name>`. Use `sk1ll fork <name>` to keep local edits as a personal skill. Updating or removing a modified Import requires `--force` to discard the edits.

## Supported tools

| What syncs | Tools |
| --- | --- |
| Skills and rules | Claude Code, Codex, OpenCode, Gemini, GitHub Copilot, Amp, Kiro |
| Skills only | Cursor, Cline, Roo Code |

Run `sk1ll harnesses --all` to see available tools. A **harness** is a configured tool on this machine. You can also [use custom folders or multiple configurations of the same tool](docs/configuration.md).

## Sync across machines

A **fleet** is a group of machines sharing one repo. [Deploy the server with Docker and connect your first machine](docs/fleet.md), then run `sk1ll fleet invite` there. Run the printed join command on the next machine.

Try changes locally before sharing them. Your tools use your **draft** right away. When you're ready, review it and push the changes you want to share.

```sh
sk1ll draft
sk1ll diff commits
sk1ll commit commits --push
```

The server tells the other machines to pull. Each machine keeps its own choices about which tools get the rule. You can change those choices in the desktop app’s **Assignment matrix**.

## Updates

The desktop app installed from the Debian package checks for updates at startup. Turn this off in **Settings → App updates**. The CLI reports new releases in `sk1ll status` unless you set `SK1LL_NO_UPDATE_CHECK=1`.

Keep the server and all machines on the same release. See the [changelog](CHANGELOG.md) for what changed.

## Documentation

- [CLI reference](docs/cli.md) covers the repo layout, commands, drafts and conflict resolution.
- [Configuration](docs/configuration.md) lists tool paths, presets and assignment options.
- [Desktop app](docs/gui.md) and [fleet setup](docs/fleet.md) cover managing several machines.
- [Known limitations](docs/known-limitations.md) explains the edge cases around sync and recovery.
- [Development](docs/development.md), [Skills API](docs/skills-api.md), [glossary](GLOSSARY.md) and [decision records](docs/adr/) cover the project internals.

## License

[MIT](LICENSE)
