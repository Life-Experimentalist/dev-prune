# 🤖 Background Automation & Subsystems in `dev-prune`

`dev-prune` (`devp`) ships native background automation subsystems for Windows, macOS, and Linux. **They install themselves — once you have said yes.** A pruner you have to remember to run is a pruner that never runs, so the parts that make dev-prune work unattended are put in place for you — at install time, and again after an upgrade if anything went missing. What they never do is arrive unannounced: a machine that has never agreed to any of this is asked first, before anything is installed, and a no is honoured for good.

---

<p align="center">
  <img src="../assets/github-readme-banner.png" alt="dev-prune — space back, nothing you can't rebuild" width="800" />
</p>

---

## ⚡ The setup pass

`devp setup` installs whatever is missing and leaves whatever is already there alone. It runs in three situations, and it is the same code in all three:

| When | Trigger |
| --- | --- |
| Installation | `scripts/install.sh` / `scripts/install.ps1` call `dev-prune setup` as their last step |
| First command after an upgrade | The stamp file `setup-stamp` in the config directory no longer matches the running version |
| Onboarding | `devp init` runs it, so registering repositories and installing the integrations are one step |
| On request | You type `devp setup` |

It installs five things:

1. **The `devp` second binary** — a real executable of the same name in the same directory, not a shell alias, so `devp` works in every shell, in an IDE terminal and in the scheduled task rather than only in the shell whose profile was edited. Refreshed when it no longer matches the binary, so an upgrade cannot leave `devp` running the previous version.

2. **The AI skill**: `SKILL.md` and its `references/` folder, exported to the config directory and to `~/.claude/skills/dev-prune/`, so AI assistants have an accurate description of the tool to read. The skill is versioned with the crate. Each setup pass and each upgrade brings the installed copy up to date, repairs a file that was edited or deleted, and removes a file an older release shipped and this one does not, but only when `skill-manifest.json` lists it and its hash still matches what dev-prune wrote. A copy from a newer release is never downgraded.

3. **File-manager icons** — `*.devprune.json` registered with the OS file manager, and the icon assets plus the JSON Schema written into the config directory. Everything it writes lives under your own config and data directories and is removed by `devp uninstall`. It touches no editor settings, no PATH and no shell profile; for editors it only prints a snippet you can paste.

4. **Git hook auto-registration** — non-blocking `post-commit`, `post-checkout` and `post-merge` hooks that run `dev-prune link . --quiet` in the background, so repositories you clone or create get tracked without a manual `devp link`.

   This sets the **global** `core.hooksPath`, and Git supports exactly one hooks directory with no way to chain two — so while it is active, Git stops looking in any repository's own `.git/hooks`. dev-prune puts that behaviour back itself: it writes a shim for **every** hook name Git looks for, and each one ends by `exec`ing the same-named hook in the repository's own hooks directory, with the same arguments, the same stdin and the same exit code. A repository-local `pre-commit` lint gate or secret scanner keeps running, and keeps being able to block the commit.

   Two names are deliberately not shimmed: `reference-transaction` and `post-index-change`. Both fire many times per ordinary operation — `reference-transaction` once per ref on every fetch — and a shell spawned that often to discover there is nothing to run is a cost you would feel and never attribute to dev-prune. If you use either, install with `--chain` instead, or run `devp hook uninstall`.

   dev-prune does not simply give up when husky, pre-commit or lefthook already hold the slot. `devp hook install --chain` takes it and writes, for every hook name, a shim that does dev-prune's own work and then `exec`s the same-named hook in the directory it displaced — same arguments, same stdin (which `pre-push` reads its refs from), same exit code, so a failing pre-commit check still blocks the commit. `devp hook uninstall` restores the original `core.hooksPath`.

   Chaining is **opt-in** (`auto_hooks_chain`, default `false`): it is behaviour-preserving, but it still rewires another tool's Git configuration, which is not something an unattended install should decide for you. With it off, the pass skips the step and says who holds the slot. It also skips if `git` is not on `PATH`, with instructions to install it.

   The chain is a snapshot. If the other tool later adds a hook there is no shim for, that hook stops firing — `devp hook status` names the drifted hooks, and `devp hook install --chain` rebuilds.

   Repositories that set `"disable_hooks": true` are not auto-registered by the hook — in `.devprune.json` for just you, or in the committed `project.devprune.json` to decide it for everyone who clones. Both files are read, and the personal one wins.

   Neither is anything under the OS temporary directory. A repository there is scratch by definition — a test fixture, a `git clone` into `mktemp -d`, a build step — and it is gone minutes after its first commit, leaving a registry entry that can never be pruned and never be found again. An explicit `devp link` in one still works; the hook simply declines to do it unasked. If a registry has already collected entries like that, `devp unlink --missing` clears all of them at once.

5. **The OS scheduler** — a Windows scheduled task, a macOS LaunchAgent, or a systemd user timer that runs `dev-prune run --yes --daemon` every `check_interval_days` days (default 2).

   The entry carries a plain-language description of what it is and how to change or remove it, and a working directory (the folder holding the binary). On Windows it also names dev-prune as the author, so Task Scheduler does not show your own account against it.

   `devp config set check_interval_days <n>` updates the real schedule as well as the setting. If the registered entry has drifted from the settings (an interval someone edited by hand, a binary that moved, a description from an older release), `devp setup` and `devp doctor --fix` patch it, and `devp doctor` and `devp daemon status` say what differs. On Windows, a scheduler that refuses the patch leaves a `scheduler-sync-refused` marker in the config directory holding what was refused, so the pass does not retry the same request every time. `devp daemon install` clears it and tries again. The patched definition is written to `task-patch.xml` in the config directory first, because `schtasks /Create /XML` only reads from a file.

   Repositories that set `"disable_daemon": true` — in either `.devprune.json` or the committed `project.devprune.json` — are excluded from this pass but stay pruneable by a manual `devp run`.

One thing is deliberately **not** in the pass: repository registration. Which directories to track is your decision, and no install should guess at it.

### The first run asks first

On a machine that has never said yes, the pass does not run — the configuration walkthrough opens instead, *before* anything is installed, and its opening screen ends with a declaration of exactly what finishing it will install: the managed copy on `PATH`, the agent skills, the Git hooks, and the schedule that runs `devp run --yes` unattended. Finish the walkthrough (accepting the recommended setup is still one key — `a`, or `Enter` held down) and the pass runs, honouring whatever you switched off on the way; quit it (`q`) and nothing is installed, now or on any later upgrade — `devp setup` remains the standing way to change your mind. In a terminal that cannot draw the full-screen view, the same question is one printed list and a `[y/N]` line.

The answer is recorded durably in the config directory (the `setup-consent` file), separately from the version stamp, so an upgrade re-checks the integrations you agreed to without ever asking the question again. Typing `devp setup` records a yes — asking for the pass by name is the answer — and `devp uninstall` clears it, so the next install asks again rather than putting back what you just removed. Machines that installed a version before 1.18.0 are not re-asked: the old flow only ever stamped after installing, so a pre-1.18 stamp is the machine having kept the integrations — consent in deed if not in word.

The question is also why an unattended run installs nothing. A CI job, a container, an invocation with its output captured — anything without a person at a terminal — gets no pass, no prompt and no stamp; the first run a person can actually see is the one that asks. That is deliberate beyond politeness: a binary that copies itself into a managed `bin` and registers a scheduled task on its first bare run is indistinguishable, from the outside, from malware establishing persistence — it is the behaviour ML malware classifiers key on, and the 1.17.0 release executable was flagged by two engines for exactly that. Asked first, the same installs become the answer to a question, and a sandbox that runs the binary bare sits at a prompt instead of recording a dropper.

The settings review half — every setting, its current value and its default, `Enter` to keep it — still happens exactly once per machine, and again only when an upgrade adds a setting you have never been shown: it is keyed to the config directory, not to the version stamp, because being asked to reconfirm `idle_days` after every upgrade would be a nuisance.

```mermaid
flowchart TD
    Trigger["install script · post-upgrade command · devp setup"] --> Gate{"DEV_PRUNE_NO_AUTO_SETUP set<br/>or auto_setup = false?"}
    Gate -->|Yes| Nothing["Do nothing"]
    Gate -->|No| Consent{"Has this machine ever said yes?<br/>setup-consent file, or a pre-1.18 stamp"}
    Consent -->|"Declined earlier"| Nothing
    Consent -->|"Never asked"| Ask["First-run walkthrough opens,<br/>before anything is installed"]
    Ask -->|"Quit q — recorded, honoured for good"| Nothing
    Ask -->|"Finished — recorded"| Alias["devp binary<br/>missing or stale?"]
    Consent -->|"Yes — typing devp setup counts"| Alias
    Alias --> Skill["SKILL.md<br/>missing or outdated?"]
    Skill --> Icons["File icons<br/>registered?"]
    Icons --> HooksEnabled{"auto_hooks = true?"}
    HooksEnabled -->|No| Daemon
    HooksEnabled -->|Yes| GitPresent{"git on PATH?"}
    GitPresent -->|No| ReportGit["Skip: explain how to install git"]
    GitPresent -->|Yes| HooksFree{"core.hooksPath free<br/>or already ours?"}
    HooksFree -->|Yes| InstallHooks["Install global hooks"]
    HooksFree -->|No| ChainOn{"auto_hooks_chain = true?"}
    ChainOn -->|Yes| Chain["Install in front,<br/>shims exec the displaced hooks"]
    ChainOn -->|No| ReportForeign["Skip: name the tool that owns it,<br/>suggest devp hook install --chain"]
    ReportGit --> Daemon
    ReportForeign --> Daemon
    Chain --> Daemon
    InstallHooks --> Daemon
    Daemon{"auto_daemon = true<br/>and scheduler absent?"} -->|Yes| InstallDaemon["Register OS scheduler"]
    Daemon -->|No| Stamp
    InstallDaemon --> Stamp["Write setup-stamp = current version"]
    Stamp --> FirstRun{"First install<br/>and a terminal to ask on?"}
    FirstRun -->|Yes| Wizard["Configuration walkthrough"]
    FirstRun -->|No| Done["Done"]
    Wizard --> Done
```
*Figure 1: What `devp setup` does, and every point at which it declines to.*

### How a repository gets registered

A repository is only ever pruned if dev-prune knows about it, and there are three ways it
comes to know: you say so, Git says so, or the scheduled pass finds it. Every way a
repository can arrive on a machine is caught by one of the three.

| How the repository arrived | What registers it |
|---|---|
| `git clone`, including from an IDE or a GUI client — they all shell out to `git` | The `post-checkout` hook, immediately |
| `git init`, or a scaffolder that runs it for you (`cargo new`, `npm create`, `degit`) | The `post-commit` hook, at your first commit. Until that commit, discovery |
| `git worktree add` | The `post-checkout` hook. A linked worktree keeps `.git` as a *file*, and that counts |
| A submodule checked out by `git submodule update` | Discovery, as a repository in its own right — pruning the parent never reaches inside it |
| Unzipped from an archive, or extracted from a tarball | Nothing Git-side fires. Discovery |
| Copied, `robocopy`'d or `rsync`'d from another machine; restored from a backup | Discovery |
| Landed by Dropbox, OneDrive, Syncthing or another sync client | Discovery |
| Appeared when you mounted a second disk or plugged in an external drive | Discovery, if a root reaches it — see below |
| Moved or renamed on disk, to any directory | Discovery finds it at the new path, recognises it by its root commit, and re-points the old row to it, history included. Without a matching root commit the old row stays until the [registry tidy-up](#what-the-scheduled-pass-registers) drops it |
| You ran `devp init`, `devp init --auto` or `devp link` | You did |

The hooks are the fast path, and they cover exactly one thing: repositories **Git itself
creates or updates**. Everything in the middle of that table — unzipped, copied, restored,
synced — never runs `git` at all, so no hook can fire for it, and no hook ever will. That
is the entire reason `auto_discover` exists.

#### The one case that still needs a hand

Discovery works outward from roots, and its roots are the parent of every repository you
already have, the directory you are standing in, and the conventional code folders under
your home. A repository unzipped somewhere with no registered neighbour, outside those
folders, that you never `cd` into, is reachable from none of them. Name the area once:

```bash
devp init /mnt/archive/restored-projects
```

From then on the neighbourhood root covers everything that ever lands beside it. It is one
command per *area*, not one per repository.

#### What is deliberately never registered

Repositories that are somebody else's dependency rather than your project. The scan does
not descend into `node_modules`, `venv`, `target`, `vendor`, `bower_components`, `AppData`
or any dot-directory, so a checkout vendored inside one is never seen at all; repositories
under a `cache` or `tmp` ancestor, or named `temp_git_*`, are seen, counted and skipped. A
Go module cache holding four hundred checkouts adds four hundred rows to nothing.

### What the scheduled pass registers

The setup pass registers no repository itself. The scheduled prune pass — `devp run
--daemon`, the thing the OS scheduler invokes — is the one place that can, and only while
`auto_discover` is on. Before pruning it looks for repositories you never added, using the
same roots as [`devp init --auto`](CLI_REFERENCE.md#1-devp-init-paths), and registers what
it finds.

It closes a gap nothing else could. The Git hook registers a repository the first time you
commit in it, which leaves out every repository you cloned and never touched again —
exactly the idle ones worth pruning. Without discovery those stay invisible, and "you
never registered it" looks identical to "there is nothing to clean up".

A manual `devp run` never does this: walking your disk looking for repositories is a
reasonable thing for an unattended pass to do and a surprising thing for a command you
just typed. A repository holding an `ignore.devprune.json` is never registered. And being
registered still only means being *considered* — a discovered repository is pruned only
once it is idle past `idle_days`, only where a lockfile proves every directory can be
rebuilt, and only after the [safety invariants](SAFETY_INVARIANTS.md) pass, so the worst a
wrong guess can do is add a row to `devp status`.

A repository you moved is not registered a second time. When discovery finds a repository
whose root commit matches a registered path that no longer exists, it re-points that
entry to the new path, keeping its prune history, freed-bytes total, idle override and
enabled flag, and says so in one line. The root commit is read only for repositories that
are new to the registry, and only when some missing entry has one on record, so a healthy
registry pays nothing. A shared name is never enough, and when two found repositories
share a root commit (a clone) or a live entry already has it, nothing is merged.

Every `devp run`, `devp status` and `devp doctor --fix` also tidies the registry itself,
without touching anything on disk. The first pass that sees a registered path missing
(or a directory whose `.git` is gone, or a linked worktree whose git directory
`git worktree prune` removed; a linked worktree's main Git directory is kept in the entry as
`main_git_dir` while it is healthy, because a deleted folder takes its own `.git` pointer
with it) records the date in `registry.json`. The entry is dropped
once it has stayed that way for 30 days, and only if its drive or share is present and the
path answers "not found" rather than "unreachable": an unplugged external drive or an
unmounted share never loses an entry. If the path comes back the clock is cleared. One
line names what was dropped. `devp unlink --missing` still clears them at once.

A repository on a drive that is not connected is **inactive**, not missing. Every pass
asks, once per drive, whether the drive is there; if it is not, its repositories are left
out of the prune pass, the status scan, discovery and every write into a repository
(config healing, `uninstall --deep`, `safe.directory`), and one line says how many were
skipped and on which drives. They are never dropped (no clock runs, and an old
`missing_since` is cleared), so a drive left in a drawer for a year still has its entries
and history when it comes back, and they return to normal on their own.

The registry also records each repository's volume identity, with the label for display,
in `registry.json` as `volume_id` and `volume_label`, filled in the first time a pass sees
the repository. The identity is the volume serial number and file system on Windows
(`win:1A2B-3C4D:NTFS`), the filesystem UUID plus the part of the filesystem that is
mounted on Linux (`linux:<uuid>:<root>`, read from `/proc/self/mountinfo` and matched to
`/dev/disk/by-uuid`), and the volume UUID on macOS (`mac:<uuid>`, read with `diskutil
info -plist`, cached for 30 seconds per volume so a pass over many repositories asks once
per volume). The system volume (`/` on Linux and macOS) is never stamped, because it is
not a drive that comes and goes.

That does two things. A drive that returns at a different place (another letter, another
mount point) is found by its identity, each of its inactive entries is checked against
the repository at the new place (same root commit), and the ones that match are
re-pointed with their history, idle override and enabled flag intact; nothing is
re-pointed on a guess, and two connected volumes with the same identity (a cloned drive)
are never chosen between. On Linux and macOS the places looked at are the usual mount
points: `/media/<user>/<label>`, `/run/media/<user>/<label>`, `/mnt` and `/media` on
Linux, `/Volumes` on macOS. And a path that now belongs to a different volume than the
one an entry was registered on is treated as inactive instead of as the same place, so a
prune pass never reaches another drive's directories by path. Entries registered before
this was recorded have no identity, and are inactive only while their drive is absent.

A filesystem with no UUID (tmpfs, most network mounts, some FAT or exFAT volumes) and a
network share have no identity. They are not followed: their entries go inactive when the
mount is gone, as before, and a disk that comes back mounted somewhere else is not found
(its old entries stay inactive, because a path on an unmounted disk is never adopted as
"moved"). Linking the repository at its new location registers a fresh entry, and `devp
unlink <old path>` removes the old one on purpose.

`devp config set auto_follow_drives false` turns the following off. It is on by default.
With it off, an inactive entry is never re-pointed to another place, whatever the drive
identity says; the safety side is unchanged, so a path that now belongs to a different
volume is still inactive and is still never pruned.

#### Checked again before each repository

The identity check above happens at the start of a pass. A pass can run long, and a disk
can be unplugged or swapped after it. So just before dev-prune prunes a repository, and
just before `devp restore` writes into one, it asks the volume at the repository's root
for its identity again. If it is the one on record, it goes ahead. If it is different,
absent or unreadable, it skips that repository, touches nothing, and prints `drive for
<repository> changed or is no longer connected, skipped`. A skip is not an error and does
not change the exit code; in `--json` the repository's result has the status
`skipped_drive` and the same line in `message`. A repository with no recorded identity,
and a path you name with `devp run <path>` that is not registered, are checked as before
(no drive question is asked).

### What the scheduled pass records

Each scheduled pass writes two things into the config directory, so that "did it run, and what did it do?" has an answer without opening the scheduler.

- **`scheduler.log`** holds one plain line per event: the pass starting and finishing, each repository pruned, skipped or failed with its reason, and any scheduler update. It rotates at 512 KiB into `scheduler.log.1`, and one earlier generation is kept.
- **`last-scheduled-pass.json`** holds the most recent pass as data: when it started and finished, whether it ended `finished`, `failed` or `skipped` (or is still `running`), the devp version and path that ran, the settings it used, the bytes freed, and the outcome and reason for each repository.

`devp daemon status` and `devp doctor` print the headline and the first few failures, and `devp status --json` carries the same record as `last_scheduled_pass`. A manual `devp run` never writes either file. `devp doctor <repository>` says why one repository was or was not pruned by the last pass.

### Where dev-prune should run

devp touches what the machine it runs on sees as local, and nothing else. Run it on the
machine that holds the repositories; each environment gets its own devp and there is no
remote mode.

- **WSL.** Install the Linux build inside the distribution (the Linux binaries are
  static musl builds). A Windows devp never registers, scans or prunes a path under
  `\\wsl$\` or `\\wsl.localhost\`: it skips it with `inside WSL, install devp in the
  distribution`, counted as skipped and not as an error. An entry already registered
  under those prefixes stays in `registry.json`, is shown as inactive and is never
  dropped.
- **Docker.** A bind mount is an ordinary path on the host, so devp on the host sees it.
  Named volumes and the inside of a container are out of scope.
- **SSH hosts, virtual machines and cloud instances.** Install devp there. It does not
  reach into another machine from outside.
- **A cloud block volume that is detached and attached again** and mounted by UUID is
  recognised as the same drive on Linux, like any other disk that returns.

Ordinary mapped drives and SMB shares are not treated specially by this rule.

#### One devp per device

Each device has one devp. Two installs on the same machine, say an npm one and a cargo
one, share one `registry.json` and one scheduler entry, and three things keep that from
turning into two passes fighting over the same repositories:

- **A run lock.** `run.lock` in the config directory is an operating-system file lock
  (`LockFileEx` on Windows, `flock` elsewhere), held for the whole of `devp run`, `devp
  restore`, `devp restore --last-run`, `devp unlink --missing`, a prune confirmed from the
  `devp status` dashboard, and the hook-triggered registration. Because the OS owns the
  lock, it goes away with the process that held it, however that process ended; a lock
  file left behind by a crash blocks nothing. While it is held, the scheduled pass and the
  git hook skip with one line naming the holder (pid, devp version, start time) and exit
  `0`. An interactive `devp run`, `devp restore` or `devp unlink --missing` prints the
  same facts and exits `1`, so a script does not mistake "did nothing" for "done". So do the
  commands that write `registry.json` or empty a cache while a pass could be rewriting it
  (`config set`, `config recommended`, the `devp config` wizard when it saves, `link`,
  `unlink`, `undo`, `init`, `doctor --fix`, `caches clear`). Read-only commands (`status`,
  `stats`, `caches`, `doctor`, `list`) never take it and never wait for it. The two that
  write only incidental bookkeeping, `status` (healing moved repositories) and `update` (the
  release-check stamp), skip that write while a pass holds the lock, still answer, and exit
  `0`.
- **A registry writer stamp.** Every save records the devp version that wrote it in a
  top-level `written_by` field. A devp that finds a newer version in that field will not
  write: the command stops with `registry.json was written by devp X, this is Y; update
  this install or remove it, see devp doctor` and exits `1`. Read-only commands still
  work. An older or equal stamp, or none at all (a registry from before the field existed),
  is overwritten and stamped as normal. Reading never rewrites the file.
- **A duplicate-install check.** `devp doctor` finds every install on `PATH`, in the config
  directory's `bin` folder and in the cargo, npm and pip locations. The same release in
  several places is one information line. Different releases are a warning, with exit
  code `0`: it lists each with its path and the command that removes it, and names which
  one the scheduled task runs and which one the git hook shims call. `devp doctor` never
  deletes or replaces a binary; the removal is yours to run.
- **A way to list and remove the extras.** `devp installs` lists every copy, on `PATH` or
  not, and says which one a new shell, the scheduler and the git hooks run. `devp installs
  clean` keeps one copy and removes the others, one confirmed step at a time, through each
  channel's own uninstall command; see [`CLI_REFERENCE.md`](CLI_REFERENCE.md#22-devp-installs---json--devp-installs-clean---keep-path).
  A copy placed by hand in a folder that is on no `PATH` and in none of the folders devp
  searches cannot be found.

Each environment has its own devp, so each has its own lock, registry and scheduler. Nothing
here crosses from one machine, WSL distribution or virtual machine to another.

### The optional cache size limit

Off by default. With `devp config set cache_auto_trim true`, the scheduled pass has one more
step, after the repository prune: it measures the Go build cache and the ccache cache (and
nothing else), and empties one with its own command (`go clean -cache`, `ccache --clear`)
when it is bigger than `cache_limit_gib` (20 by default, whole GiB, per cache). Both are
caches whose loss costs only recompute time. The Go module cache and every download cache
are left out on purpose, and a cache dev-prune would have to delete as a directory is never
eligible.

It runs the same code as `devp caches clear`, so a partly cleared cache is reported as
partly cleared and the freed bytes land in "Caches emptied" in `devp stats` and `devp
history`. A cache that will not clear is a line in the output, not a failed pass. The step
runs inside the pass, so it sits behind the same gates as the prune, and `devp run
--dry-run` lists what it would empty and clears nothing. While the setting is off, nothing
is measured. See [the reference](CLI_REFERENCE.md#7-devp-caches---volume-volume---json--devp-caches-clear-manager)
for the reasoning and the JSON key.

### Turning it off

On a machine that never accepted the first-run walkthrough there is nothing to turn off — nothing was installed. For one that did, five switches, from narrowest to widest:

```bash
devp config set auto_hooks_chain false   # never displace another tool's hooks (already the default)
devp config set auto_discover false      # the scheduled pass never registers a repository you did not add
devp config set auto_daemon false        # no OS scheduler
devp config set auto_hooks false         # no global git hooks
devp config set auto_setup false         # no automatic pass at all
```

For containers, CI images and automated builds, set the environment variable instead — it needs no config file and overrides all of them:

```bash
export DEV_PRUNE_NO_AUTO_SETUP=1
```

To skip the pass at install time, the installers take a flag — `--no-auto-setup` for the shell script, `-NoAutoSetup` for the PowerShell one — and read `DEV_PRUNE_NO_AUTO_SETUP=1` as the equivalent for a one-liner that has nowhere to put an argument. Both are read before `dev-prune setup` is ever called; see [Installer options](RELEASES_AND_MANUAL_INSTALL.md#installer-options).

Being honest about the environment variable: by the time you can type `DEV_PRUNE_NO_AUTO_SETUP=1 devp …`, dev-prune is already installed, so as a way of avoiding the first pass it is redundant with the flag. It stays because its real job is the *steady state*: a Dockerfile or CI image that has the variable in its environment gets no scheduler, no hooks and no writes outside the config directory on any later command, without needing a config file baked in. dev-prune also detects CI and container environments by itself (`CI`, `GITHUB_ACTIONS`, `/.dockerenv`, `container`, and friends) and treats them as unattended without being told, so in practice the variable is for the cases that detection misses.

`devp uninstall` removes the scheduler, the hooks and the `devp` copy, stamps the current version so the next command does not put them straight back, and clears the recorded first-run answer — a yes should not outlive the things it agreed to. The next *upgrade* therefore asks the first-run question again instead of quietly reinstalling what you removed.

The variable is symmetric: with `DEV_PRUNE_NO_AUTO_SETUP=1` set, `devp uninstall` is hands-off about the same integrations it never would have installed — it leaves the scheduler and the agent skills alone (saying so in its output), and its stray-copy sweep searches only the directories on `PATH` rather than guessing extra install locations from the home folder. Managing the integrations by hand includes removing them by hand.

`devp setup --status` reports what is installed, what is not, and why, without changing anything.

---

## ⚙️ Background Subsystem Execution Flow

```mermaid
flowchart TD
    OS[OS Background Scheduler<br/>Task Scheduler / LaunchAgent / systemd] -->|Every check_interval_days| DaemonPass["devp run --yes --daemon"]
    GitActivity[Git Activity<br/>post-commit / post-checkout / post-merge] -->|On Git Command| HookRegister["devp link . --quiet"]

    HookRegister --> RegisterWorkspace["Register Workspace in registry.json"]

    DaemonPass --> CheckReg{Workspace in registry.json?}
    CheckReg -->|No| Skip[Skip Workspace]
    CheckReg -->|Yes| CheckIgnoreFile{ignore.devprune.json exists?}
    CheckIgnoreFile -->|Yes| Skip
    CheckIgnoreFile -->|No| CheckDisableDaemon{disable_daemon: true in either config file?}
    CheckDisableDaemon -->|Yes| Skip
    CheckDisableDaemon -->|No| CheckIdle{Idle >= Threshold?}
    CheckIdle -->|Yes| EnforceLockfile[Verify & Enforce Lockfile]
    EnforceLockfile -->|Success| Prune[Safely Remove Bloat Dirs]
    EnforceLockfile -->|Fail| Abort[Abort Deletion & Log Review Snippet]
```
*Figure 1: Background Automation Execution Architecture.*

#### Diagram Description & Element Breakdown
- **OS Background Scheduler**: Native OS scheduler executing background maintenance every 2 days.
- **Git Activity**: Shell triggers firing on Git commits, checkouts, or merges.
- **HookRegister**: Registers current Git repository in `registry.json` with zero execution delay.
- **RegisterWorkspace**: Appends workspace path to `~/.config/dev-prune/registry.json`.
- **DaemonPass**: Silent background pruning pass across registered workspaces.
- **CheckReg**: Validates if directory path is registered.
- **CheckIgnoreFile**: Fast 0ms presence check for `ignore.devprune.json`.
- **CheckDisableDaemon**: Reads `disable_daemon` from the per-repo config — `project.devprune.json` and `.devprune.json` both, the personal file winning where they disagree.
- **CheckIdle**: Evaluates git commit log and file `mtime` modification timestamps.
- **EnforceLockfile**: Safety gate executing lockfile verification pass with timeout.
- **Prune**: Removes the directories the matching adapter owns (`node_modules`, `.venv`, `vendor`, `Pods` — whichever of the thirty-seven applies).
- **Abort**: Preserves files if lockfile verification fails.

---

## 🛠️ CLI Controls & Configuration

Even though background subsystems run automatically, developers have granular controls via the CLI:

### 1. Background Daemon Controls
- **Check Status**:
  ```bash
  devp status daemon
  # Alias for: devp config daemon status
  ```
- **Disable for Current Workspace**:
  ```bash
  devp config . daemon disable
  # Sets disable_daemon: true in .devprune.json
  ```
- **Disable / Enable Globally**:
  ```bash
  devp config daemon disable
  devp config daemon enable
  ```

### 2. Git Hook Controls
- **Check Git Hook Status**:
  ```bash
  devp status hook
  # Alias for: devp config hook status
  ```
- **Disable Hooks for Current Workspace**:
  ```bash
  devp config . hook disable
  # Sets disable_hooks: true in .devprune.json
  ```
- **Disable / Enable Hooks Globally**:
  ```bash
  devp config hook disable
  devp config hook enable
  ```

---

## 🖥️ OS-Native Scheduler Specifications

### Windows: Task Scheduler (`schtasks`)
- **Task Name**: `DevPrune`
- **Schedule**: Every `check_interval_days` days (2 by default)
- **Registration info**: the description and the `dev-prune` author, plus the folder of the binary as the working directory
- **No terminal window**: the task runs `devpw.exe`, a windowless build of the binary
  that ships beside `dev-prune.exe` in every Windows archive and is placed by
  `cargo install`. It is the same relationship `pythonw.exe` has to
  `python.exe`. It has no console for Windows to show, so nothing flashes at the
  logged-in user, and because it still runs in your own session it keeps access to mapped
  network drives and Dev Drives. If that task cannot be registered, setup falls back to a
  hidden password-less task (an S4U logon), then to a visible task, so the daemon is
  never lost. Details and diagnostics in
  [INSTALLATION_ISSUES.md §10](troubleshooting/INSTALLATION_ISSUES.md#10-a-terminal-window-flashes-briefly-after-logging-in-windows).
- **PowerShell Verification**:
  ```powershell
  schtasks /Query /TN DevPrune
  ```

### macOS: LaunchAgent (`plist`)
- **Location**: `~/Library/LaunchAgents/com.devprune.daemon.plist`
- **Schedule**: Every `check_interval_days` days, written as seconds (172,800 for the default 2)
- **Registration info**: the description as a comment in the plist, and the folder of the binary as `WorkingDirectory`
- **No terminal window**: launchd runs a LaunchAgent without attaching a terminal, so a
  background pass is invisible by design — there is nothing to hide and nothing to
  configure.
- **Launchctl Verification**:
  ```bash
  launchctl list | grep devprune
  ```

### Linux: systemd User Timer
- **Service**: `$XDG_CONFIG_HOME/systemd/user/dev-prune.service` (default `~/.config/systemd/user/`)
- **Timer**: `$XDG_CONFIG_HOME/systemd/user/dev-prune.timer`
- **Description**: the service and the timer both carry a `Description=`, and the service sets `WorkingDirectory=` to the folder of the binary
- **Trigger**: `OnBootSec=` plus `OnUnitActiveSec=`, so a machine that was switched off still gets its pass shortly after the next boot.
- **No terminal window**: a systemd user timer runs its service without a controlling terminal, so the background pass never opens one.
- **Systemctl Verification**:
  ```bash
  systemctl --user status dev-prune.timer
  ```
