# Background automation

Open this for the scheduler, Git hooks, the setup pass, or anything that runs without the user typing a command.

The integrations install themselves: at install time, and again on the first command
after an upgrade if anything went missing. `devp setup` is that same pass run by hand,
and `devp setup --status` reports without changing anything.

It installs five things, the `devp` second binary, the exported skill (`SKILL.md` plus its `references/` folder, kept current by the setup pass), global Git
auto-registration hooks (`post-commit`, `post-checkout`, `post-merge`, each running
`dev-prune link . --quiet` in the background), the OS scheduler (`schtasks` on Windows, a
LaunchAgent on macOS, a systemd user timer on Linux) running `dev-prune run --yes
--daemon`, and the file-manager icon registration for `*.devprune.json`.

It declines rather than forces. It skips the hooks when `git` is not on `PATH`. It does
not touch editor settings, `devp config icon` registers the icon with the **OS file
manager** (Explorer, Finder, Nautilus and friends) and, for editors, only *prints* a
`settings.json` snippet for you to paste. And the setup pass itself registers no
repository: installing the integrations and deciding what to track are separate.

Discovery happens in the *scheduled* pass instead. With `auto_discover` on, the default,
`dev-prune run --daemon` looks for unregistered repositories using the same roots as
`devp init --auto` and registers what it finds; a manual `devp run` never does, and
`devp config set auto_discover false` stops it. Nothing about that widens what gets
deleted: a newly registered repository is pruned only once it is idle past `idle_days`,
only where a lockfile proves every candidate directory can be rebuilt, and only after the
same safety invariants pass, so the worst a wrong guess costs is an extra row in
`devp status`. A repository holding an `ignore.devprune.json` is not registered at all.
A repository that was moved is not registered twice: when discovery finds one whose root
commit matches a registered path that no longer exists, that entry is re-pointed to the new
path with its history. Separately, every `devp run`, `devp status` and `devp doctor --fix`
drops a registry entry (never anything on disk) that has been missing, or has stopped being
a git checkout, for 30 days, and only while its drive or share is present, so an unplugged
drive never loses entries. A repository on a drive that is not connected is **inactive**:
left out of every pass, never dropped, back to normal when the drive returns. The
registry records each repository's volume identity (`volume_id`: serial and file system on
Windows, filesystem UUID on Linux, volume UUID on macOS), so a drive that returns under
another letter or mount point is recognised and its entries are re-pointed with their
history (`auto_follow_drives`, on by default, turns that off), and a path now held by a
different volume is inactive, never treated as the same place. A filesystem with no UUID
and a network share have no identity: they go inactive when unmounted and are not
followed. Just before each repository is pruned or restored the drive is asked again, and
a mismatch skips that repository with `drive for <repository> changed or is no longer
connected, skipped` (status `skipped_drive` in `--json`, not an error, exit code
unchanged). A Windows devp never registers, scans or prunes a path under `\\wsl$` or
`\\wsl.localhost`: install devp inside the distribution instead.

> Git supports exactly one global `core.hooksPath`, and while it is set Git stops
> looking in any repository's own `.git/hooks`. dev-prune restores that itself: it writes
> a shim for every hook name Git looks for, each ending by `exec`ing the repository's own
> hook of the same name with the same arguments, stdin and exit code, so a repo-local
> `pre-commit` gate still runs and can still block the commit. `reference-transaction`
> and `post-index-change` are left unshimmed on purpose; both fire many times per
> ordinary fetch and the shell spawns would be a cost users feel. dev-prune also does not
> simply give up when another tool holds the slot. `devp hook install --chain` takes the slot and writes a shim per hook
> that `exec`s the displaced directory's hook of the same name, same arguments, same
> stdin, same exit code, so husky, pre-commit or lefthook keep running exactly as before.
> `devp hook uninstall` restores the previous `core.hooksPath`. Chaining is **opt-in**
> (`auto_hooks_chain`, default `false`): unattended setup will not rewire another tool's
> Git configuration, so with it off the pass skips the hooks and names the owner. The
> chain is a snapshot, a hook the other tool adds later has no shim; `devp hook status`
> names the drifted ones and `devp hook install --chain` rebuilds. To decline the whole
> thing instead: `devp config set auto_hooks false` and `devp config hook disable`.

Off switches, narrowest first: `auto_hooks_chain`, `auto_discover`, `auto_daemon`,
`auto_hooks`, `auto_setup`. None of it installs until the machine’s first attended
run accepts the setup walkthrough, quitting that installs nothing, durably. For containers
and CI, `DEV_PRUNE_NO_AUTO_SETUP=1` overrides all five with no config file, the same
variable the install scripts read, so setting it once covers install time and every run
after it.

## What the scheduler did

The scheduled pass records itself in the config directory. `devp daemon status` prints when the last pass ran, how it ended (`finished`, `failed`, `skipped`, or `running`) and the first few repositories that failed. `devp doctor` prints the same, and `devp doctor <repository>` says what the last pass did with that one. `devp status --json` carries it as `last_scheduled_pass`. The full lines are in `scheduler.log` (and `scheduler.log.1`), and the structured record is `last-scheduled-pass.json`. A manual `devp run` writes neither. Answer "did it run last night" from these before anything else.

The registered entry also follows the settings: `devp config set check_interval_days <n>` updates the real schedule, and when the entry has drifted (a changed interval, a moved binary, an old description) `devp doctor` and `devp daemon status` say what differs and `devp setup` or `devp doctor --fix` patch it. Run `devp daemon install` if the status says the scheduler refused an update.
