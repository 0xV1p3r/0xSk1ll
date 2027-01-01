# Skills API

These endpoints use the Daemon's local Unix socket. Shared Rust types are in
`sk1ll_core::content` and re-exported by `sk1ll_daemon::local_api`.

## Inventory

`GET /skills` returns an array of entries with this exact shape:

```json
{
  "name": "pdf",
  "item": "skill:pdf",
  "id": "01KAC9SRJZ9Z5SSWRBQE76YS69",
  "type": "personal",
  "description": "Work with PDFs",
  "draft": "added",
  "in_baseline": false,
  "path": "/home/me/skills/personal/pdf",
  "enabled_harnesses": ["claude", "codex"],
  "clashes_with_repo": false,
  "tags": ["documents"],
  "variants": []
}
```

`type` is `personal`, `import`, `rule`, or `unmanaged`. `item` is
`skill:<name>` or `rule:<name>`, and is null for unmanaged Skills. The Item ID
field `id` is omitted for unmanaged Skills. It is null for an item that has no
Item ID yet; the next reconcile writes one, and until then the item follows the
Harness defaults.
`description` is a string or null. `draft` is `added`, `modified`, `deleted`,
or null. `in_baseline` says whether the commit checked out here has it.

`path` is the absolute Skill directory or Rule file in the repo. It can
name a missing path for a deleted Draft item. Unmanaged entries have a null
`path`; each location supplies its own absolute path instead.
`enabled_harnesses` uses this Machine's current Assignment and the Harness's
supported content types. A Rule's frontmatter restricts it further. It is
empty for unmanaged entries.

`tags` is sorted. It is empty for unmanaged entries and while `tags.toml`
doesn't parse.

An unmanaged entry uses the same fields:

```json
{
  "name": "pdf",
  "item": null,
  "type": "unmanaged",
  "description": "Work with PDFs",
  "draft": null,
  "in_baseline": false,
  "path": null,
  "enabled_harnesses": [],
  "clashes_with_repo": false,
  "tags": [],
  "variants": [
    {
      "hash": "sha256:...",
      "description": "Work with PDFs",
      "locations": [
        {"harness": "claude", "path": "/home/me/.claude/skills/pdf"},
        {"harness": "codex", "path": "/home/me/.codex/skills/pdf"}
      ],
      "resumable": false
    }
  ]
}
```

Identical copies share one variant. Multiple variants mean the content differs.
The entry's description comes from its first variant; each variant also has its
own description. `resumable` marks the variant identical to an existing
personal copy of the same name, which an interrupted Adopt left behind (see
[Adopt and fork](#adopt-and-fork)). `clashes_with_repo` means a repo Skill
already has this name and no variant is resumable. When one is, only the
resumable variants can be adopted. Repo entries always have an empty
`variants` array and `clashes_with_repo: false`.

## Search, tags, lint and explain

`GET /skills/search?q=pull+request` searches file contents and returns
`{"items": [...], "truncated": false}`. Each item has `item` (`skill:<name>`,
`rule:<name>` or `unmanaged:<name>`), up to three `matches` and `more`, the
number left out. A match has `path`, `line` (null when the path itself
matches), `text` and, for an Unmanaged skill, `harness`. A query under two
characters finds nothing; one over 200 is refused. `truncated` means the search
stopped at its read limit. Items deleted in the Draft are searched as `HEAD` has
them. Names, descriptions and tags are the client's to
search in the inventory. See [Search and filter](gui.md#search-and-filter) for
how words match.

`POST /items/tags` takes `{"item": "skill:pdf", "add": ["Docs"], "remove": []}`
and returns the item's tags as saved, `{"item": "skill:pdf", "tags": ["docs"]}`.
It edits `tags.toml` in the Draft.

`POST /items/tags/bulk` takes `{"items": ["skill:pdf", "rule:style"], "add":
["docs"], "remove": []}`, makes the same change to each item in one write, and
returns each item's tags. If it can't change one of them, it changes none.

`GET /lint` returns `{"findings": [...], "checked": 12}`. A finding has `code`,
`severity` (`error` or `warning`), `uncertain`, `item` (null for the repo
itself), a repo-relative `path`, `line`, `message` and `action`.

`GET /explain?item=skill:pdf&harness=claude` explains one item on this Machine;
`harness` is optional. Each entry of `harnesses` has the `setting` and its source, `not_applicable`, the
`placement` and `issues`, each with a `message` and an optional `action` and
`command`.

## Collections

`GET /collections` returns `{"collections": [...], "problem": null}`. A
collection has `id`, `name`, `description` and `items`, each with an `id` and
an `item`, which is null if no item has that Item ID now. If
`collections.toml` can't be read, the list is empty and `problem` says why.

`POST /collections` takes `name` and optional `description` and `items`
(`skill:<name>` or `rule:<name>`). `POST /collections/edit` takes the `id` and
what changes: `name`, `description` (empty removes it), `add`, `remove`, and
`remove_ids` for members no item has any more. Both return the collection.
`POST /collections/delete` takes `{"id": "..."}` and returns 204. All three
change `collections.toml` in the Draft, then sync. A name another collection
has, in any case, is refused.

Where a collection is on is in the [Assignment](#assignment-writes).

## Relations and impact

`GET /relations` returns every item in brief, `{"items": [...], "cycles": [...], "problem": null}`.
An item has `requires`, `missing` (those the repo lacks), `unmet_in` (Harnesses
it is on in without something it requires) and `suggestions`, the number of
references nobody confirmed. `problem` says why `relations.toml` or
`collections.toml` can't be read.

`GET /relations/item?item=skill:pdf` returns one item's `outgoing` and
`incoming` links, its `collections` and `cycles`, what it lacks in each of
`harnesses`, and what its `deletion` would affect. A link's `kind` is
`requires`, `recommends` or `refers`. `evidence` has the `path`, `line` and
shortened `text` that name the other item.

`POST /relations/edit` takes
`{"item": "skill:pdf", "set": [{"target": "skill:ocr", "kind": "requires"}], "remove": []}`
and returns the item's relations. It edits `relations.toml` in the Draft.

`POST /impact` takes a planned change, such as
`{"do": "delete_item", "item": "skill:pdf"}`, and changes nothing. It returns
the items the change turns `on` and `off` in each Harness, the requirements
that are met now and would be `unmet`, and for a deletion the items it is
`required_by`.

`POST /imports/related` takes the `source`, `git_ref` and `commit` of a resolved
link and the `paths` of skills in it. It returns the skills those mention, read
from what was fetched. It imports nothing.

## Tree and text

`GET /skills/tree?item=skill:pdf` returns a flat array, sorted by path traversal:

```json
[
  {"path": "SKILL.md", "kind": "file", "size": 123},
  {"path": "references", "kind": "directory", "size": 0},
  {"path": "references/example.md", "kind": "file", "size": 42}
]
```

`kind` is `file`, `directory`, or `symlink`. Sizes are bytes; directories have
size zero. Tree browsing does not follow directory symlinks. Working-tree
results omit `.git`, `.sk1ll-tmp` and a skill's root `.sk1ll-placement` file.

`GET /skills/file?item=skill:pdf&path=SKILL.md` returns:

```json
{
  "path": "SKILL.md",
  "text": "---\ndescription: Work with PDFs\n---\n...",
  "fingerprint": "sha256:…",
  "binary": false,
  "too_large": false,
  "size": 123
}
```

Both endpoints require `item`. Use `rule:git` to browse a Rule, whose
single file is named `git.md`. For unmanaged Skills use `unmanaged:pdf`, with
`hash=sha256:...` to choose a variant. Hash is required when variants differ.
Optional `harness=claude` chooses a location within that variant; otherwise its
first location is used. URL-encode query values.

`path` is required for file reads and is relative to the Skill folder. A
Rule accepts only its own filename. Absolute paths, parent components and
symlinks are refused on Unix. Other platforms use best-effort containment checks. Invalid UTF-8 or NUL bytes set
`binary: true` and `text: null`. Files larger than 1 MiB set `too_large: true`
and `text: null`; their binary status is not inspected.

Repo reads use Draft content on disk. Fully deleted Draft items use their
committed version from Git `HEAD`. Deleting only `SKILL.md` still exposes any
remaining Draft files. Unmanaged reads use the selected Harness location.

### Save a file

`POST /skills/file` takes a JSON body with the item, relative path, new text
and the fingerprint returned by the read:

```json
{
  "item": "rule:git",
  "path": "git.md",
  "content": "# Git\n",
  "expected": "sha256:…"
}
```

The fingerprint is null for Baseline fallback and when there is no text preview. Saves require an
existing UTF-8 text file of at most 1 MiB in a Personal Skill or Rule. Rule
frontmatter must parse. Fork an Import or Adopt an Unmanaged skill before
editing. The Daemon refuses symlink traversal on writes.

A successful save returns `204 No Content` and reconciles the Draft and
Harnesses. A stale fingerprint returns `409 Conflict`. To replace the new
disk contents, read the file again and use its new fingerprint. See
[Known limitations](known-limitations.md#a-concurrent-save-in-the-library-editor)
for a write that lands after the final fingerprint check.

## Adopt and fork

`POST /skills/adopt` takes:

```json
{"harness": "claude", "name": "pdf"}
```

Success is HTTP 204 with no body. The existing `POST /conflicts/adopt` accepts
the same body and also supports unmanaged Skills.

Adopt selects the chosen variant and its identical copies across Harnesses.
It refuses an existing repo Skill with different content or an Import with the
same name. An identical personal copy is accepted so an interrupted Adopt can
be retried: that variant is `resumable` in `GET /skills`, and the Library offers
Resume adoption for it. Differing Harness copies stay unmanaged.

Adopt copies the selected content into `personal/<name>/` with a new Item ID and
explicitly enables it for each Harness with a matching copy. If that fails, only
a copy created by this request is taken back, and only while it still matches a
source.

Sync then replaces the selected Harness copies through normal displacement,
retaining originals in recovery. Other Harnesses follow their new-Skills
defaults. Success is returned after these steps finish.

Refresh on the `draft` and `status` SSE events at `GET /events`.
`GET /draft`, `/items`, `/conflicts` and `/conflicts/displaced` answer from
the Daemon's last reconcile, brought up to date first unless an engine
operation is running; then they answer at once with the previous state, and
the `draft` or `status` event follows the reconcile that catches up. Add
`?fresh=true` to act on what is listed: the read then waits for a running
engine operation and reconciles first. The CLI does so for `restore --all`,
`conflicts` and `recover list`; the GUI keeps reads that never wait.
Adopt emits `draft` after creating the Draft and after finishing replacement.

`POST /imports/fork` already takes:

```json
{"name": "pdf"}
```

It returns HTTP 204 with no body, turning the Import into a personal Skill in
Draft. Errors use the existing non-2xx JSON body:

```json
{"error": "a repo skill named `pdf` already exists"}
```

## Rename

`POST /items/rename` renames a personal Skill or Rule in the Draft.

```json
{"kind": "skill", "name": "pdf", "to": "documents"}
```

It returns `{"item":"skill:documents"}`. The rename keeps the Item ID, so the
Assignment follows the item on every Machine. Restore both Draft entries to
undo a rename.

### Assignment writes

`GET /items` includes the `id` of each Skill and Rule for the Assignment matrix.
`GET /assignment` returns this Machine's `assignment` and its `revision`.
`PUT /assignment` accepts `changes` and an optional `expected` revision. An item
toggle takes `harness`, `kind`, `item_id`, `enabled` and the optional display
`name`. A null `enabled` clears the explicit toggle. A default change takes
`kind: "new_skills_default"` or `"new_rules_default"` and a boolean `enabled`.
A collection is set with `kind: "collection"` and its ID in `item_id`; a null
`enabled` makes it decide nothing there. To turn one on for every item in it,
clear the items' own toggles in the same write.
`replace` maps Harness names to whole Assignments that take the place of theirs
before `changes`. Unknown Item IDs are accepted and inert. A stale `expected`
returns 409 and changes nothing.

`PUT /peers/{id}/assignment` sends the same body to a linked Machine, and there
`expected` is required. It returns 400 if that Machine doesn't allow it, or if
the body sets a collection and that Machine reports none (`report.collections`
is missing), 409 if
its Assignment moved on, and 503 if it isn't connected, or if the connection
dropped before it answered. In that last case the error says the change may or
may not have been made. Nothing is queued or sent again.

The report in `GET /status` carries `inventory_complete` and an optional `inventory_error`.
An inventory is incomplete while Item ID metadata is unreadable, an item has
no Item ID yet, two items share one, or a Pull is pending (the Daemon then
keeps reporting its last inventory).
When an item is replaced with a different ID under the same name, `GET /items`
returns separate Baseline and Draft rows.

`POST /assignment/harness/{harness}` takes `{"enabled":false}` and sets both
defaults, every explicit toggle and every collection setting for that Harness. It returns the
Assignment update, including any local placement errors.

## Sync and instruction previews

`GET /harnesses/{name}/render` uses this Machine's Draft and Assignment.
It returns an array of files with `path`, `format` (`block` or `rules`),
`content` (the rendered rules that `sk1ll render` prints), and
`next_content` (the complete proposed file, including text outside a managed
block). `differs` compares the proposed file with the file on disk. `diff`
is a unified diff, or an empty string when the file matches. A diff can
include proposed changes that sync will leave for conflict resolution.

`POST /sync` with `{"dry_run":true}` returns `actions`, `conflicts` and a `fingerprint`
without applying changes or running recovery. Each action has `harness`,
`kind` (`create`, `update`, `remove`, or `conflict`), `item`, `name`,
`dest`, and `reason`. `GET /sync` returns the same plan. Both endpoints accept
an optional `force` boolean, which defaults to false. Use GET when a Daemon
might predate dry-run support.

A regular `POST /sync` replans and applies. Supply the preview’s `fingerprint` to apply a reviewed plan. The Daemon checks it under the engine lock after recovering interrupted writes. If the plan changed, it returns 409 with the fresh preview. Copy-mode placements
are hashed after staging. A mismatched copy stays unpublished and also returns
409 with a fresh preview. Earlier placements may already have applied.
A completed sync returns remaining `conflicts`, the recovery entries that
hold a change (`kept`, such as each hand edit a forced sync overwrote) and
any placement `errors`.

## Conflicts and recovered content

`GET /conflicts` lists Harness conflicts: Harness content that differs from
the Draft, to adopt or overwrite. `GET /conflicts/displaced` lists every
recovery entry, each with an `id` to adopt or discard. An entry with
`changed` holds a change (a save during a swap, a Draft edit Adopt
replaced, the original of an adopted unmanaged skill that holds a `.git`
the copy left out) and needs the user; one without it is as sk1ll set it
aside. One with `overwritten` too is an edit the user chose to
overwrite (Overwrite, `sync --force`, Restore), as it was: it stays until adopted or
discarded, but needs no one. A write to it since clears `overwritten`.
`state` says what those two mean to the user: `changed` (needs them),
`overwritten` or `unchanged`. `source` says what set it aside: `harness` (a
sync or an Adopt, `harness` naming where) or `pull` (a pull or a
Restore, in the skills repo's working tree; its `harness` is `pull`).
`POST /conflicts/displaced/discard` deletes the entries whose `ids` it gets
and returns those it couldn't as `left`, each with its `error`.
`overwritable` (Harness conflicts only) is false where
`POST /conflicts/overwrite` would refuse, because sk1ll didn't place what is
there.
`adoptable` is false where Adopt can't tell where the content goes (a skill
link, content with no record of where it came from, or a destination since
taken by another item), by the same resolution Adopt uses short of its walk
through the history; `POST /conflicts/diff` with its `id` then compares it
with nothing. The original of an adopted unmanaged skill goes back into that
skill. The
Machine's report counts Harness conflicts and changed entries that aren't
`overwritten`, by item and Harness: that is the Conflict status and the
app's badge.

## Harness change and import update preconditions

`POST /harnesses/preview` returns a `fingerprint` for the config snapshot.
Supply it with the same `change` to `POST /harnesses/apply`. Apply returns
409 if the file changed and 400 with an update prompt if the client omits the
fingerprint. `GET /harnesses/config/path` returns the configured path as a JSON
string and works even when the file cannot be parsed.

Send `POST /imports/{name}/update-reviewed` with `{"expected":"<sha>","force":false}`
to check the upstream commit resolved during the fetch. It returns 409 if the
commit differs. Set `force` to `true` to overwrite local edits. Clients require
this route for reviewed updates and prompt for a Daemon restart if the route
is missing. Regular updates use `POST /imports/{name}/update` and can take
`?force=true`.

## Linked Machines, backup and divergence

| Endpoint | What it does |
|---|---|
| `GET /peers` | This Machine's identity, the linked Machines and the requests to be linked. Unless `link` is `connected`, a Machine's `report` and `assignment` are as of `last_contact` |
| `POST /peers/probe` | Who answers at a `destination`, over SSH or at `sk1ll://host:port` where a linked Machine listens. With `machine`, a linked Machine's identity, any other Machine there is a `problem`. Changes nothing |
| `POST /peers` | Asks the `machine` that answered at `destination` to be linked. Refused if another one answers now |
| `POST /peers/{id}/answer` | `{"accept": true}` agrees to a request, `false` turns it down |
| `POST /peers/{id}/manage` | `{"allow": true}` lets a linked Machine change this one's Assignment |
| `PUT /peers/listen` | `{"address": "100.64.0.4:47600"}` lets linked Machines connect there without SSH, `null` stops that. The port can be left out. `listener` in the answer says whether it worked |
| `DELETE /peers/{id}` | Ends a link |
| `POST /backup` | `{"do":"set","url":"..."}`, `{"do":"remove"}` or `{"do":"automatic","enabled":true}` |
| `POST /backup/check` | Fetches from the backup and applies nothing |
| `POST /push`, `POST /pull` | Sends commits to the backup; applies newer ones from it |
| `GET /divergence?source=backup` | A preview of merging that history. `source` is `backup` or a linked Machine's identity |
| `POST /divergence/resolve` | Commits the merge as `settled`. Refused if either commit of the preview moved |
| `POST /clone` | Takes the repo from a Git URL or a local path, only where there is none. The path starts with `/` or `~/`; any other relative one gets a 400 |
| `POST /harnesses/confirm` | Ends the review of a repo that came from elsewhere |

The `peers` event says that `GET /peers` changed.
