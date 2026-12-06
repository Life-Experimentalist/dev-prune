---
name: dev-prune
description: Use when the disk is full or low ("no space left on device"), when node_modules, target, .venv, vendor or other dependency folders or package-manager caches are large or keep growing, when a build fails because a dependency folder is missing after a prune (use devp restore, never reinstall by hand), when Git reports "dubious ownership" after a reinstall or on a new machine, when the dev-prune scheduler is not pruning, or for any dev-prune or devp question. It frees space across 38 package managers and refuses to delete what a lockfile cannot rebuild.
version: 1.25.0
---

# dev-prune (`devp`)

`dev-prune` deletes dependency and build directories that a lockfile can rebuild, from
Git repositories that have been idle, and refuses to delete anything it cannot prove is
recoverable. `devp` is the same executable under a second name; either works.

The user should not have to learn this tool. Work out what they want, run the command,
and explain the result in plain terms. This file covers everyday use. The `references/`
files beside it hold everything else; the index is at the end.

## When to use it without being asked

Reach for devp whenever one of these comes up, and offer it even if the user never named it.

- The disk is full, low, or a command failed with "no space left on device". Start with
  `devp run --dry-run` (what a prune would free) and `devp caches` (where the rest is).
- A big `node_modules`, `target`, `.venv`, `vendor`, `Pods`, `_build` or cache is the topic.
- A build or test fails because a dependency folder is missing and devp may have pruned it:
  run `devp restore <path>`. Never `npm ci`, `pip install` or the like by hand for a
  directory devp removed. `devp history` shows whether devp took it.
- Git says "dubious ownership", typically after a reinstall or on a new machine. Run
  `devp trust --fix-ownership` only after showing the user the list it prints and asking.
- The scheduled prune seems not to be running. Run `devp setup --status`, then
  `devp daemon status` (when the last scheduled pass ran, how it ended, what failed),
  then `devp doctor`, then `devp stats` (a `scheduled` line at zero passes means nothing
  has run unattended).

## Everyday commands

| The user wants | Run |
| :--- | :--- |
| "how much can I get back?" | `devp run --dry-run` |
| "clean up" / "free space" | `devp run --dry-run`, show it, then `devp run -y` |
| "clean this project" | `devp run . -y` |
| "clean everything but the API project" | `devp run --except api -y` |
| "put the dependencies back" | `devp restore .` |
| "undo that prune" | `devp restore --last-run` |
| "show my repos" / "worst offenders" | `devp status` (a plain table when not a TTY), `devp status --top 10` |
| "what has it saved me?" | `devp stats` |
| "what did the scheduled run delete?" | `devp history`, then `devp history --pass 1` for one pass in full |
| "where is my disk going?" | `devp caches` (read-only; sizes every package-manager cache) |
| "why isn't it cleaning this?" | `devp doctor .`, or `devp run --explain` for every repo |
| "is anything wrong?" | `devp doctor`; `devp doctor --fix` repairs broken integrations |
| "track my projects" | `devp init ~/Code`, or `devp init --auto` to find them |
| "track / stop tracking this repo" | `devp link .` / `devp unlink .` |
| "the registry has folders I deleted" | `devp unlink --missing` |
| "is the background stuff working?" | `devp setup --status`; `devp daemon status` for the last scheduled pass |
| "what's my config?" / "change a setting" | `devp config show` / `devp config set <key> <value>` |
| "never touch this repo" | create `ignore.devprune.json` in its root |
| "is there a newer version?" | `devp update` (asks before installing; never installs from a script) |

Not here? `references/commands.md` has the rest of the command map, global flags, exit
codes and the run lock. `devp man` prints the manual.

Exit codes: `0` success (including "nothing idle enough"), `1` the command failed (read
stderr, do not retry blindly), `2` bad arguments (fix the command).

## Rules you must keep

1. Dry-run before deleting. Run `devp run --dry-run`, show what would be reclaimed, and
   only then delete. The exception is a user who has already seen the plan or says "just
   do it".
2. Never work around a verification failure. When a lockfile check fails, devp prints the
   exact fix command. Surface it. Do not delete the directory or the lockfile by hand, and
   no flag skips the check.
3. `--ignore-idle` only lifts the idle-day wait, so a repo the user is working in can be
   pruned. Ask first. It never bypasses lockfile verification. When someone reaches for
   it, they are usually stuck on something else: `devp run --dry-run` names the actual
   reason per repository.
4. `devp uninstall --deep` wipes configuration. Confirm first.
5. Never `rm -rf` a bloat directory by hand. The way to delete is `devp run . --dry-run`
   then `devp run . -y`, which verifies the lockfile and records itself, so
   `devp restore --last-run` can undo it. The way back is `devp restore`.
6. Clearing a package-manager cache (`devp caches clear ...`) costs a re-download for every
   project on the machine. Only do it when the user asks, say what it costs, and let devp
   ask its own question. Never `docker system prune --volumes` or any bulk volume delete;
   a volume holds the only copy of its data. `~/.m2/repository` is never cleared by devp.
7. Never run `devp config wizard`. It is a full-screen configurator for a person, and its
   first screen is a one-time declaration the user must read. Use `devp config set`. Say what
   you changed.
8. Do not change a setting, turn on an adapter, clear a cache or delete anything the user
   did not ask for. Suggest it, say what it does, and wait for a yes.

The code enforces the hard limits (a `.git` root only, lockfile verified first, symlinks
never followed, nested repositories never crossed, atomic state writes). Details and the
full list of what devp never does are in `references/safety.md`.

## Suggest these when you see them

Offer one at a time, in a sentence, with the command, and ask before running a change.
Mention a suggestion again only if the situation changes.

- No cache cap, or a cache that is large. `devp caches --json` lists each cache with its
  size. When a manager holds over 20 GiB with no cap, `devp caches` ends with a line
  naming it and the exact `devp config set cache_max_gb "..."` command for a 10 GB cap
  (existing caps kept). Offer that as printed, or `default=10` otherwise (the value is
  GB). A cap only marks a cache that is over it in `devp caches`; it never deletes
  anything. Clearing what is over the cap is a separate step,
  `devp caches clear --over-cap all`, which asks.
- Package managers present but switched off. `devp run --dry-run` ends with a
  `Detected, but switched off` section (the `recommendations` key in `--json`) naming
  opt-in adapters such as Rust `target/` that would have found something. Offer
  `devp config set enable_<name> true` for the ones the user cares about. See
  `references/adapters.md`.
- Repositories Git refuses to read. `devp run` reports them and never prunes them.
  Offer `devp trust --fix-ownership` after showing the list.
- Registered repositories whose folder is gone (`path_missing` in `--json`). Offer
  `devp unlink --missing`. If the repo was only moved, `devp link <new path>` keeps its
  history.
- A user who runs devp by hand often and has no scheduler. Offer `devp setup`.
- Settings never tuned. `devp config recommended --detected` turns on opt-in build
  adapters only for tools the registered repositories use and that are installed here;
  plain `recommended` turns on all of them. Both print every change and neither
  overwrites a value the user set (those are listed as "Kept yours"). A missing tool is
  one line of information with an install command; never run it for them.
- A directory the user wants left alone. `.remember` is never pruned. Anything else goes
  in `prunable.exclude` in `.devprune.json`, which every adapter now honours.

devp prints one line asking for a GitHub star, once per machine, after a run that freed
space. Do not repeat it or star anything on the user's behalf.

## Reading output yourself

Add `--json` to `run`, `status`, `stats`, `history`, `scores`, `trust` or `caches`. Each
prints exactly one JSON document on stdout, warnings go to stderr, and it never prompts.
`status --json` and `stats --json` change nothing at all.

```bash
devp status --json          # what exists, what is reclaimable, are the integrations up
devp run --dry-run --json   # what a pass would do, with exact byte counts
devp caches --json          # every cache, sized, largest first
devp stats --json           # what has already been reclaimed
```

Quote `totals.reclaimable_bytes` for "how much could I free". Check `summary.errors` in a
run for "did anything go wrong". Parse permissively: new fields are added without
notice, and the `schema` integer only changes when a field is removed or renamed. Match
on the lowercase status tags, never on the human wording. In `status --json`,
`why_not_candidate` says why a repository would be skipped, `restore_command` puts its
dependencies back, and `last_scheduled_pass` is the last unattended pass. Field meanings
are in `references/json.md`.

## This skill and its version

The `version:` in the frontmatter is the dev-prune release this was written for. devp keeps
its installed copies of this skill and `references/` current by itself: the next time it
runs after an upgrade, it brings them forward and repairs a missing or edited file. If
`devp --version` and the version above ever differ, run `devp skill` once, then re-read this
file. A newer skill is never replaced by an older devp.

## Which reference to open

Open a file only when the question needs it. Paths are relative to this file.

| Question about | File |
| :--- | :--- |
| Any command not listed above, global flags, exit codes, the run lock | `references/commands.md` |
| Safety guarantees, what devp never does, the full rules | `references/safety.md` |
| Cache sizes, caps, clearing, Docker and other container engines | `references/caches.md` |
| Config keys, per-repository files, declared directories | `references/config.md` |
| Changing settings on the user's behalf | `references/changing-settings.md` |
| Scheduler, Git hooks, setup pass | `references/automation.md` |
| Adapters, opt-in build adapters, monorepos | `references/adapters.md` |
| `--json` fields and status values | `references/json.md` |
| Install copies, updates, channels, uninstall | `references/install-and-update.md` |
| Editor rules files and onboarding prompts | `references/agent-rules.md` |
| A symptom and its fix, recipes | `references/troubleshooting.md` |
| Project documentation links | `references/docs.md` |
