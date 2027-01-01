# Assignment is machine-local

Status: accepted. Generalized from "standalone Assignment is machine-local" when the Server was removed ([ADR 0011](0011-machines-are-autonomous-peers.md)). Amended by [ADR 0018](0018-collections-are-shared-their-activation-is-not.md).

Which skills and rules are enabled in which Harness is decided by the Machine those Harnesses are on. Its Assignment lives in `~/.local/state/sk1ll/assignment.json`, or the path selected by `SK1LL_ASSIGNMENT`. The Engine, in a daemon or in a CLI command's process ([ADR 0008](0008-cli-is-a-client-of-the-engine.md)), reads and changes this file, and so may a hand edit. Changes apply immediately to this Machine's Harnesses. They never enter the skills repo or need a commit: turning a skill on or off is an operational toggle, and routing it through commit and push would make it a review chore.

No other Machine holds an authoritative copy. What another Machine shows of this Assignment is a cached view, and a change made from there is a request to this Machine's Engine.

## Consequences

- The file is in the state directory, not the cache: nothing else holds the Assignment, and clearing caches must not turn everything back on.
- The daemon watches `assignment.json` so hand edits take effect too. A pending Harness rename is finished by the Engine, under the machine lock, before it reconciles; reading the file never finishes one, and previews plan with it finished in memory.
- A toggle is saved by a compare-and-swap against the file and its revision, so a hand edit landing while it is made becomes a revision of its own and the toggle is made again on top of it. A write may name the revision it was made from, and is refused if that is no longer the current one.
- A separate record next to the state file stores a monotonic revision for API readers.
- Each revision is recorded in a local history that can be compared, undone and restored ([ADR 0014](0014-the-assignment-has-a-history.md)); this ADR first said there is no Assignment log. The desktop Assignment matrix can still undo its latest change from its notification while the revision matches.
- Assignment uses Item IDs ([ADR 0006](0006-items-have-stable-ids.md)). A toggle takes effect when the Machine has the matching item.
- The Assignment can have a [collection](0018-collections-are-shared-their-activation-is-not.md) on or off in a Harness. That setting is local like a toggle, but what the collection holds is in the repo. So a commit, from here or another Machine, can change what a Harness gets while the Assignment and its revision stay the same.
- A new local repo starts with everything on. A Machine that connects to a repo other people or Machines already filled places nothing until its Harness selection has been reviewed.
