# Safety rules and guarantees

## Non-negotiable rules

1. **Dry-run before deleting.** Run `devp run --dry-run` and show what would be
   reclaimed before running anything that deletes. The only exception is when the user
   has already seen the plan or explicitly says "just do it".
2. **Never work around a verification failure.** If a project fails lockfile
   verification, `devp` prints the exact command to fix it. Surface that command. Do not
   delete the directory manually, do not delete the lockfile, do not pass a flag to skip
   it, no flag can skip it.
3. **`--ignore-idle` only lifts the idle-day wait.** It lets a repository the user is
   actively working in be pruned. Ask first. It does not bypass lockfile verification.
   The flag was `--force` before 1.0.0; that spelling still works and prints a note.
   When a user reaches for it, they are usually stuck on something else entirely, the
   eight reasons a directory is skipped are in the troubleshooting table in `references/troubleshooting.md`, and `devp run --dry-run` names the actual one per repository.
4. **`--deep` on uninstall wipes configuration.** Confirm with the user before using it.
5. **dev-prune never upgrades itself unasked.** Its one background network request is a
   release check against GitHub's public releases page (no body, no identifier, no usage
   data, at most weekly, disabled by `devp config set update_check false`;
   `DEV_PRUNE_OFFLINE=1` keeps the whole process off the network regardless of any
   setting). Nothing is downloaded until someone says yes: `devp update` asks `[y/N]` at
   a terminal when a newer release exists, and that or `devp update --install` fetches the release binary for
   the platform, refuses it unless its SHA-256 matches the sidecar published beside it,
   and writes it to every copy this installation runs. `auto_update`, on by default,
   `devp config set auto_update false` to stop it, does that same verified download at
   the end of a prune pass, and never runs a package manager unattended. `version_lock`,
   off by default, outranks all of it: with `devp config set version_lock true` nothing
   dev-prune does replaces the binary, including a re-run of the install one-liner, and
   there is no flag that bypasses it. The alternative is the install
   channel's own command, re-run the `install.sh`/`install.ps1` one-liner,
   `npm install -g dev-prune@latest`, `bun add -g dev-prune@latest`, `pnpm add -g
   dev-prune@latest`, `yarn global upgrade dev-prune`,
   `uv tool upgrade dev-prune`, `pipx upgrade dev-prune`, `pip install --upgrade
   dev-prune`, `winget upgrade --id VKrishna04.dev-prune`, `scoop update dev-prune`,
   `brew upgrade dev-prune` (via the `Life-Experimentalist/tap` tap, a copy installed
   by formula URL instead has no tap to consult, so re-run that URL line),
   `cargo binstall dev-prune --force` (prebuilt), or
   `cargo install dev-prune --force` (compiles). `devp update --channels` prints that
   whole table offline, for when the stale copy is on a machine you are not sitting at.
6. **Never `rm -rf` a bloat directory by hand.** If devp deleted it and it is needed
   again, the way back is `devp restore`, not the package manager's own install. If the
   user wants it gone, the way is `devp run . --dry-run` and then `devp run . -y`
   (`--ignore-idle`, after asking, if the repository is active): the pass verifies the
   lockfile first and records itself, so `devp restore --last-run` can undo it. A
   hand-typed `rm -rf` has neither the proof nor the undo. Harnesses with command hooks
   can turn this rule and the volume rule below into a confirmation prompt instead of
   trusting memory, a copy-paste hook lives in `docs/IDE_INTEGRATION.md` (see `references/docs.md`).

## What it will never do

Useful when the user asks "is this safe?", these are enforced in code, not conventions:

- Operates only inside a directory containing a `.git` root.
- Never deletes a bloat directory whose lockfile is missing, unparseable, or (for
  `requirements.txt`) lists no packages.
- Never follows a symlinked or junctioned bloat directory, that storage belongs to
  something else.
- Never crosses into a nested repository; a submodule is pruned as itself or not at all.
- Never executes anything named in a repository-tracked file. `.devprune.json` and
  `project.devprune.json` hold inert data only, and deserialize into the same eight keys,
  so a cloned repository cannot grant itself `allow_manifest_rewrite` or name a
  post-prune command however it is configured.
- Never touches a package-manager cache on its own, with one opt-in exception: when the
  user turns on `cache_auto_trim`, the scheduled pass empties the Go build cache or the
  ccache cache if it is over `cache_limit_gib` (20 GiB by default). It is off by default,
  never touches any other cache, and a Git hook never clears one. Do not turn it on unless
  the user asks. `devp caches` reports their sizes and prints the clear command, and
  `devp caches clear <manager>` runs it, the report prints both that and the manager's
  own command per row, because only the first is counted in `devp stats`, but only when
  the user asks for it, and it asks
  before it acts. Do not reach for `clear` to free space: a cache is shared by every
  project on the machine, so no one lockfile can prove it is recoverable, and it is what
  makes `devp restore` fast. Suggest it only when the user has said they want the disk
  space more than the speed. The one exception worth offering unprompted is
  `--unused`: a manager no registered repository uses has nothing behind it, so
  emptying it costs no re-download for anything still on the disk.
- Never deletes container disk on its own. No prune pass, scheduler or Git hook reaches
  an engine, and none ever will. `devp caches clear <engine>`, `docker`, `podman`,
  `nerdctl`, `finch`, Apple's `container`, does, when the user names it: it runs `builder prune -a -f`, `image prune
  -a -f` and `container prune -f`, prints them first, asks, and counts what came back on
  `devp stats`. Suggest it when the user wants disk space and has containers; the cost is
  a pull of the whole layer stack and a cold build cache next time.
- **Never a bulk volume delete, and never `docker system prune --volumes`.** Not through
  dev-prune, whose table contains no `volume prune` and no `--volumes` anywhere, and not
  by you running one yourself on the user's behalf. An image can be pulled again; what is
  inside a volume is the only copy, and `--volumes` is how a local database disappears.
  If the user asks to reclaim volume space, point them at `devp caches clear docker
  --include-volumes`: after the narrow steps it lists the unused volumes by name and the
  user types the numbers of the ones to delete, each pick one unforced `volume rm`. You
  cannot run that for them: it refuses `--yes`, `--json` and a piped stdin, so the
  typing of each number is the consent, and that is the design. What you *can* run is
  `devp caches clear docker --include-volumes --dry-run`: it deletes nothing, lists the
  unused volumes by name and size, and prints the exact command above for the user to
  paste at their own terminal. That is the whole hand-off: prepare the list, relay it,
  hand over the command, stop. The hand-off is also timed: the real command only works
  within ten minutes of a completed dry run for that engine, and typed cold it runs the
  dry run instead and says so, so tell the user to paste the line while the list is
  fresh. Do not translate a pick into `docker volume rm` yourself:
  a raw engine command is never measured, while a pick made through devp is counted on
  `devp stats`, which is the reason the flag exists inside devp at all. The dry-run list
  is drawn before the narrow steps run, so the real run can offer *more* volumes than
  you saw, because containers deleted by the pass free the volumes they were holding. docker
  and podman only; the other engines cannot narrow their listing to unused volumes, so
  there the user runs `<engine> volume ls` and decides by name themselves.
- Never empties `~/.m2/repository`. Maven's local repository is an install target as well
  as a download cache, `mvn install:install-file` puts artifacts there that exist in no
  remote at all, so `devp caches` sizes it and prints `rm -rf ~/.m2/repository` and
  stops. `devp caches clear maven` is a usage error that says why; `clear all` skips it.
  If the user wants that space, hand them the command; do not run it for them.
- Non-ASCII paths are not a special case. A repository at
  `ワークスペース/项目目录名称测试/프론트엔드` scans, verifies, prunes and restores like any
  other, on Windows, macOS and Linux. Terminal tables pad by display column, not by
  character, so full-width names stay aligned. Program messages are English only.
