# Troubleshooting

Start with `devp doctor` for the installation, or `devp doctor <path>` for one repository,
it runs every check in the table below at once, changes nothing, and ends by naming the
single reason a prune pass would or would not touch that repository. Exit `1` means
something is genuinely broken; warnings alone exit `0`. When the verdict says findings
can be repaired automatically, `devp doctor --fix` mends them, it re-runs the same setup
passes automatic installation uses, so it can never do more than `devp setup` would, and
it never performs a first-time install. Reach for the table when you need the fix for a
specific symptom the report named.

| Symptom | Cause | Fix |
| :--- | :--- | :--- |
| `devp: command not found` | The bin directory is not on `PATH` in this shell | `devp -V` prints the bin directory and a PATH audit. Open a new terminal; if it persists, re-run the installer |
| Command works as `dev-prune` but not `devp` | The second executable is missing, `devp` is a real binary next to `dev-prune`, not a shell alias | `dev-prune setup` |
| "not a git repository" | dev-prune only operates inside a `.git` root | `git init`, or point at the real repository root |
| Repository shows as **Active**, nothing pruned | Committed or modified inside `idle_days` | Expected. `devp config set idle_days N`, or `--ignore-idle` for one run (ask first) |
| A directory is **Not examined (adapter idle window)** | That adapter waits longer than the repository has been idle, `build_idle_days` (45) for the opt-in build adapters, or its `adapter_idle_days` entry | Expected. Wait it out, lower the window, or `--ignore-idle` for one run (ask first) |
| Repository shows **Ignored** | `ignore.devprune.json` exists, or `"ignore": true` | Delete the file, or press `i` in `devp status` |
| A project in the repository is never listed | It sits deeper than `scan_depth` (6 levels) | `devp config set scan_depth N`, or set `"scan_depth"` in that repository's `.devprune.json` |
| A small bloat directory is never offered | It is under `min_size_mb` | `devp run --min-size 0` for one pass, or `devp config set min_size_mb 0` |
| A repository is not in `devp status` at all | It was never registered, or it holds an `ignore.devprune.json`, which a bulk scan declines to register | `devp link .` in it, `devp init <parent dir>`, or `devp init --auto` to work the roots out. `devp link` registers an opted-out repository too; deleting the file is the other way |
| **No longer a git repository** | The directory is still on disk but its `.git` is gone, the clone was recreated by hand, or `git worktree prune` removed a worktree | `devp unlink <path>` drops the entry (`--missing` will not, it only clears paths that are gone), or `git init <path>` makes it a repository again if the directory is worth keeping tracked. The registry drops it itself after 30 days. Reported, never an error: the pass still exits `0` |
| **Path Missing** | The directory was moved or deleted | If moved: `devp link <new path>` alone, the matching root commit adopts the old entry, history and all, and the dead row goes (the scheduled pass does the same for a repository it discovers). If deleted: `devp unlink <old path>`, or `devp unlink --missing` for a registry full of them; left alone, the entry is dropped after 30 days while its drive or share is present |
| **Inactive** (drive not connected) | The repository's drive is unplugged or unmounted, or its letter now belongs to a different volume | Plug the drive back in; nothing else is needed. `devp unlink --missing` leaves these entries alone on purpose, `devp unlink <path>` removes one deliberately |
| Lockfile verification fails | The lockfile has drifted from the manifest, and verification is read-only so it refuses rather than repairing | Run the exact command dev-prune printed (it is the writing form for that ecosystem), in that project. Or `devp config set allow_manifest_rewrite true` to let dev-prune run it during the pass. Never delete the lockfile |
| "holds package(s) that the lockfile does not record" | Something was installed without recording it, `npm install --no-save`, a bare `pip install` into a pinned venv, an ad-hoc `uv pip install` | `devp status --drift` lists every such environment with the exact record command (`npm install <pkg>`, `uv add <package>`, `pip freeze > requirements.txt`). Run it, or uninstall the extras. Never delete the directory manually |
| "holds dev-prune, which requirements.txt does not account for" | The tool was `pip install`ed inside that project's own virtualenv, so it is an unrecorded package in the very environment it would prune | Move it out, `pip uninstall dev-prune`, then `uv tool install dev-prune`, or record it deliberately with `pip freeze > requirements.txt`. Either one makes the environment prunable. The refusal is the ordinary unrecorded-package one; only the suggested repair differs |
| "`npm` is not available" | that manager is not installed, or not on `PATH` | Install it. dev-prune will not delete a tree it cannot prove it can rebuild |
| Verification times out | A slow registry or a very large project | `devp config set command_timeout_secs 1800` |
| Hooks not installed | `git` absent from `PATH`, or another tool owns `core.hooksPath` | `devp setup --status` says which. Install git, or `devp hook install --chain` to sit in front of the other tool and forward to it |
| Scheduler not running | `auto_daemon false`, or the pass was declined | `devp setup --status`, then `devp daemon install` |
| Scheduler ran but a repository was not pruned | The last pass skipped or failed it | `devp daemon status` lists the failures, `devp doctor <repository>` gives that repository's reason, and `scheduler.log` in the config directory has every line |
| Scheduler runs at the wrong interval, or the entry is out of date | The registered entry drifted from `check_interval_days` or this release | `devp doctor --fix` or `devp setup` patches it; if `devp daemon status` says the scheduler refused the update, `devp daemon install` |
| Automation came back after uninstall | The first-run question was answered yes again, uninstalling clears the recorded answer, so nothing reinstalls without a new one | Decline the walkthrough when asked, or `devp config set auto_setup false` |
| A bloat directory was skipped silently | It is a symlink or junction | Expected and deliberate, it points at storage the repository does not own |

## Recipes

**Audit a machine's reclaimable space, safely:**
```bash
devp init ~/Code        # register everything under a workspace root
devp run --dry-run      # report only, deletes nothing, runs no manager
```

**When nobody has said where the code is:**
```bash
devp init --auto --dry-run   # the roots it worked out, and what it would register
devp init --auto             # register all of it
```

**Reclaim space, then get one project working again:**
```bash
devp run -y
devp restore ~/Code/the-one-I-need-now
```

**Set up on a fresh machine without background automation:**
```bash
DEV_PRUNE_NO_AUTO_SETUP=1 devp init ~/Code
devp config set auto_setup false
```

**Diagnose before asking the user anything:**
```bash
devp doctor          # installation: binary, PATH, install channel, config, integrations, registry
devp doctor .        # this repository: why it would or would not be pruned
```
