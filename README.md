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
  <a href="#install">Install</a> · <a href="#quick-start">Quick start</a> · <a href="docs/cli.md">CLI reference</a> · <a href="docs/machines.md">Several machines</a>
</p>

Write a code review skill once and use it in both Claude Code and Codex. Keep your deployment skill in Codex on your workstation. **0xSk1ll** lets you choose which skills and rules each tool gets on each machine.

Use the Linux desktop app or the `sk1ll` CLI. Everything runs locally, and one machine is enough. Several machines [sync directly with each other](docs/machines.md), over SSH or a port you open, with no server to host. Any Git remote can be a backup.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/library-dark.png">
  <img src="assets/library-light.png" alt="The Library shows code-review enabled in Claude Code and Codex, and deploy enabled only in Codex.">
</picture>

## Install

You need **Linux** and **Git 2.40 or newer** on your `PATH`. Choose a [release download](https://github.com/0xV1p3r/0xSk1ll/releases/latest) for your machine.

| Linux system | Download | Includes |
| --- | --- | --- |
| Debian or Ubuntu (x86_64) | `0xSk1ll_<version>_amd64.deb` | Desktop app and CLI |
| x86_64 | `sk1ll-<version>-x86_64-linux.tar.gz` | Desktop app and CLI |
| ARM64 | `sk1ll-<version>-aarch64-linux.tar.gz` | CLI |

Download `SHA256SUMS` to the same directory and run `sha256sum --check --ignore-missing SHA256SUMS` to verify the package.

- **Debian package** — Run `sudo apt install ./0xSk1ll_<version>_amd64.deb` with the downloaded filename.
- **Archive** — Extract it and copy the binaries you want to `~/.local/bin`. The desktop app needs GTK 3 and WebKitGTK 4.1.
- **CLI from source** — Run `cargo install --path crates/sk1ll-cli` from this checkout.

## Quick start

Open the desktop app or run `sk1ll setup`. Start a new skills repo, select your tools and start the background daemon.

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

A **skill** is a folder containing a `SKILL.md` file. Write your own with `sk1ll new skill code-review`, or add one from GitHub. The [sk1ll skill](skills/sk1ll/SKILL.md) teaches your agents to manage skills and rules with the CLI.

Choose **Library → New → Add sk1ll skill…** for an editable copy bundled with the app. It works offline and stays as you edited it across upgrades. If the name is taken, find `sk1ll` in the Library instead. For an Import you can update from GitHub, use the following command instead of adding the bundled copy.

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

You need SSH access from one machine to the other. [Tailscale works too](docs/machines.md#on-a-tailnet). Ask on one machine and agree on the other:

```sh
sk1ll peer add me@laptop     # on desktop, shows a code
sk1ll peer accept desktop    # on laptop, once it shows the same code
```

Your tools use your **draft** right away, so you can try changes locally. When you commit, linked machines get the change directly.

```sh
sk1ll draft
sk1ll diff commits
sk1ll commit commits
```

Each machine keeps its own choices about which tools get the rule. You can change those choices in the desktop app’s **Assignment matrix**, for a linked machine too if you allow it there. If two machines commit while apart, both histories stay until you merge them with `sk1ll resolve`.

A linked machine can change the instructions your agents follow. [Link only machines you trust](docs/machines.md).

## Back up

```sh
sk1ll backup set git@github.com:me/skills.git
sk1ll backup auto on
```

If your SSH agent asks for approval, choose **Settings → Git backup → On commit** or run `sk1ll backup mode on-commit`. This tries once when you commit a Draft. If authorization fails, choose **Retry** when ready.

The backup is a plain Git remote, and nothing depends on it. `sk1ll clone <url>` brings your skills, rules and their history back. [Assignments, drafts and links stay on each machine](docs/machines.md#restore-from-a-backup).

## Updates

The desktop app installed from the Debian package checks for updates at startup. Turn this off in **Settings → App updates**. The CLI reports new releases in `sk1ll status` unless you set `SK1LL_NO_UPDATE_CHECK=1`.

Keep linked machines on the same release. See the [changelog](CHANGELOG.md) for what changed. If you ran a `sk1ll-server` with 0.5.0 or older, read its upgrade notes first, because 1.0.0 removes the server and migrates nothing from it.

## Documentation

- [CLI reference](docs/cli.md) covers the repo layout, commands, drafts and conflict resolution.
- [Configuration](docs/configuration.md) lists tool paths, presets and assignment options.
- [Machines, backup and the daemon](docs/machines.md) covers linking machines, Git backup and restoring from one.
- [Desktop app](docs/gui.md) describes its screens, updates and build.
- [Known limitations](docs/known-limitations.md) explains the edge cases around sync and recovery.
- [Development](docs/development.md), [Skills API](docs/skills-api.md), [glossary](GLOSSARY.md) and [decision records](docs/adr/) cover the project internals.

## License

[MIT](LICENSE)
