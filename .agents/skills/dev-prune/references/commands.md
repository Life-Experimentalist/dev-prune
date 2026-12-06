# Commands, global flags, exit codes, run lock

Open this when the user wants a command that is not in the everyday list in `SKILL.md`.

## Command map

| The user wants | Run |
| :--- | :--- |
| "how much space can I get back?" | `devp run --dry-run` |
| "show me my repos" | `devp status` (interactive; prints a plain table when not a TTY). In the dashboard: `s` sorts, `f` filters, `/` searches, display only, the totals always cover every registered repository. `Tab` hides or shows the inspector pane (per-directory sizes, a 26-week commit sparkline, the largest entries inside the bloat). The mouse works: click selects a row, double click toggles it in Prune-Select mode, click in the inspector focuses it like `Tab`, the wheel moves the selection or scrolls the pane under the pointer, a sideways or Shift wheel scrolls the columns; `DEV_PRUNE_NO_MOUSE=1` turns it off so the terminal can select text |
| "just the worst offenders" / "top 10 biggest" | `devp status --top 10`, trims the list, never the totals |
| "how much has graphify/understand-anything left behind?" | `devp status` (the Tools line/block), or `repositories[].tools` in `--json`. Report-only: never suggest deleting `graphify-out/` or `.understand-anything/`, there is no lockfile behind either |
| "how much has this saved me?" / "what did it clean last week?" | `devp stats`, lifetime total from pruning, a separate one from `devp caches clear <manager>`, a third from `devp caches clear <engine>`, prune passes, the last pass, and the repositories that gave back the most. The three are never added: they cost a reinstall, a re-download everywhere, and a full image pull respectively |
| "which package manager is costing me the most?" / "is the scheduler actually running?" | `devp stats` again, its last two sections break the same reclaims down by package manager and by what started each pass (`manual`, `scheduled`, `dashboard`). A `scheduled` line at zero passes means nothing has run unattended; check `devp status daemon` |
| "which pass deleted what?" / "what did the scheduled run take last night?" / "why is my node_modules gone?" | `devp history`, one line per pass: when, what started it (`manual`, `scheduled`, `dashboard`), how much, how many directories and repositories. `devp history --pass 1` opens one in full: the exact command line that ran it and every directory removed, grouped by repository. This is the command that answers "was that me or the daemon?", and the only one that can, because nothing else records the trigger |
| "give me the whole history to look at" / "export what it has been doing" | `devp history --export` writes the JSON document to the user's documents folder, `--export <path>` to exactly where they say. Prefer `devp history --json` when *you* are the reader; prefer `--export` when the user wants a file. The per-pass detail list is capped at 200 entries on a terminal and never when redirected, so `devp history --all > passes.txt` is complete |
| "what are my biggest cleanups?" / "show me the high scores" / "leaderboard" | `devp scores` (same report as `devp history --scores`; `--json` for a document): the all-time three largest single-repository cleanups and three largest whole passes, medals on the top three of each, read from the same pass log as `devp history` |
| "add tab completion" | `devp completions <bash\|zsh\|fish\|powershell\|elvish>`, prints the script to stdout; the user redirects it |
| "clean up" / "free space" | `devp run --dry-run`, then `devp run -y` |
| "clean this project" | `devp run . -y` |
| "clean it even though I'm working on it" | `devp run . --ignore-idle -y`, **ask first** |
| "clean everything but the API project" | `devp run --except api -y`, never verified, never deleted, never reinstalled |
| "put the dependencies back" | `devp restore .` |
| "undo that prune" / "I need it all back" | `devp restore --last-run`, reinstalls exactly what the last pass deleted, in every repository it touched, rebuilding each virtual environment on the Python version it was originally built with |
| a build fails because `node_modules` (or `.venv`, `vendor`, any pruned directory) is missing | `devp restore <path>`: anything devp removed goes back through devp, not through `npm ci`, `pip install` or the manager run by hand. Restore reuses the same detection, so a monorepo gets every project's install in one command, virtual environments come back on the Python they were built with, and the timed reinstall feeds the `restore_estimate` other commands report. When in doubt whether devp took it at all, `devp history` names the pass; `devp restore --last-run` covers everything the last pass deleted |
| "what is dev-prune allowed to do on my machine?" / "is this safe?" | `devp trust`, the guarantees the code enforces, then this machine read live: scheduler, hooks, and the three settings that widen anything (`require_confirmation=false`, `allow_manifest_rewrite`, opt-in adapters, `enable_cargo`, `enable_gradle`, `enable_maven`, `enable_swift`, `enable_dart`, `enable_mix_build`, `enable_vcpkg`, `enable_cmake_build`, `enable_dotnet_build`, `enable_godot`, `enable_unity`, `enable_unreal`, `enable_defold`, `enable_cocos`, `enable_zig`, `enable_stack`, `enable_cabal`, `enable_sbt`, `enable_nx_turbo`, `enable_platformio`), then every copy of `dev-prune`/`devp`/`devpw` on the machine, everything on `PATH` plus each channel's install directory even when it has dropped off `PATH`, with the version it was built as, the manager that installed it, its SHA-256 and a VirusTotal lookup URL for that digest, the running one first. The version is read out of the file rather than by running it, so it is absent for anything built before 1.17.0, and the highest copy is marked `latest release` only when a release check has confirmed that; otherwise `newest here`, which is a claim about this disk and not about the project. Read-only; the digests are computed locally and the URLs are printed, never fetched, nothing is uploaded and nothing found is executed. Several copies is normal, not a finding: report the differing digests as "these update separately" and point at `devp uninstall` for the one they do not want |
| "git says dubious ownership" / "devp run says it cannot examine my repos" | `devp trust --fix-ownership`, adds every registered repository Git refuses to read to the global `safe.directory` list, after showing the list and asking; `--yes` for a script. Repositories Git will not read have no known age and are never pruned, which is why `devp run` reports them (`run --json` carries them as `git_ownership` with `paths`, `fix_command` and `needs_consent`; `status --json` gives such a repository the state `untrusted_owner`). The command is also offered, default No, by `doctor --fix`, `setup` and an interactive `run`, never from a script, `--yes`, `--json`, `--dry-run` or the scheduler |
| "did I install anything my lockfiles don't know about?" | `devp status --drift`, every environment holding packages its lockfile never recorded, with the one command that records them. A pure read; this is what a prune would refuse on |
| "why isn't it cleaning this?" | `devp doctor .`, ends by naming the one reason a pass would or would not touch it. Across every repository at once: `devp run --explain`, read-only, every verdict listed including the quiet ones (still active with the actual age, opted out, under the size floor). Conflicts with `--json`; the `--json --dry-run` document already carries every status |
| "is anything wrong with my install?" | `devp doctor` |
| "fix whatever's broken" | `devp doctor --fix`, repairs installed-but-broken integrations (stale twin, stale `devpw` scheduler binary, dead-target hooks/scheduler, drifted chain, missing SKILL.md, dead registry entries); never a first-time install |
| "track my projects folder" | `devp init ~/Code` |
| "find my repos for me" / "set it up, I don't have a list of where my code is" | `devp init --auto`, works the roots out instead of being told them, and `PATHS` is ignored. Three sources: the parent directory of every repository already registered (the one that reaches a second drive), the workspace you are standing in, and the conventional code directories under the home directory (`Code`, `Projects`, `Developer`, `dev`, `src`, `repos`, `git`, `work`, `workspace`, `Documents/GitHub`, `source/repos`, `go/src` and the like). A root inside another root is dropped so a tree is walked once, and the home directory itself is never a root, scanning it would walk every cache on the machine. Each root is walked to the same 8 levels an ordinary `devp init` uses, and `--dry-run` works. Registering is not pruning, a new row still waits for `idle_days` and still needs a lockfile to prove every candidate directory rebuildable, so the worst a wrong guess costs is an extra row in `devp status` |
| "track this repo" | `devp link .` |
| "stop tracking this" | `devp unlink .` |
| "the registry is full of folders I deleted" | `devp unlink --missing`, clears every entry whose directory is gone |
| "I moved a repo and it lost its history" | Usually nothing to do: the next `devp status`, `devp run` or `devp doctor` heals it. An entry whose directory is gone follows the repository into a sibling `Archive/`-style directory, or anywhere its root commit proves it is the same repository, keeping its stats; a deleted AI-agent worktree entry is dropped; a bare name match alone never merges. If it was moved somewhere heal cannot prove: `devp link <new path>`, matching root commits let it adopt the old entry |
| "undo that" | `devp undo` (reverts the last `init` or `link`) |
| "never touch this repo" | create `ignore.devprune.json` in its root, or press `i` in `devp status` and confirm with `y`. A bulk scan will not even register it |
| "what's my config?" | `devp config show` |
| "change a setting" | `devp config set idle_days 30` |
| "is the background stuff working?" | `devp setup --status` |
| "set it all up" | `devp setup` |
| "turn the automation off" | `devp config set auto_setup false` |
| "man pages" / "show me the manual" / "what commands are there?" | `devp man`, the contents page, every command grouped by what it is for. `devp man <command>` for one page (the same text as `devp <command> --help`). Roff only where something formats it: a redirect or a pipe gets roff, `devp man \| man -l -` reads it formatted, `devp man --dir ./man` writes the full set |
| "what version?" | `devp -V` (also prints OS, arch, config path, PATH audit) |
| you need to *read* the answer rather than show it | add `--json` to `run`, `status`, `stats`, `history`, `trust` or `caches`, see `references/json.md` |

Global flags, valid on any subcommand: `--dry-run`, `--ignore-idle` (`--force` is the
deprecated alias), `--yes` / `-y`. A deleting `devp run`, registry-wide or targeted,
lists what would go and asks first; without a terminal it exits with an error naming
`--yes` instead of hanging, so a scripted run must pass `-y` (the rows above already do).

A `.` wherever `[PATH]` appears means the current working directory, and it is the
default for `init`, `link`, `unlink`, `restore` and `config project`, so `devp link` and
`devp link .` are the same command. `devp run` is the exception: with no path it runs
across *every* registered repository, and `devp run .` restricts it to this one. A
leading `~` is expanded by dev-prune itself, so `devp init ~/Code` works in PowerShell
and cmd as well as in bash.

Shorthands: `devp hook`, `devp daemon` and `devp icon` are the `config` subcommands of
the same name, and `install` / `uninstall` / `on` / `off` work wherever `enable` /
`disable` does. A misspelled action is rejected, not silently treated as `status`.

## Exit codes

| Code | Meaning | What you should do |
| :---: | :--- | :--- |
| `0` | Success, including "nothing was idle enough to prune" and a cancelled TUI selection | Report what happened; do not retry |
| `1` | The command failed; the reason is on stderr | Read stderr, act on it, do not retry blindly |
| `2` | The arguments were not usable | Fix the command, consult the command map above |

A run in which any repository failed exits `1` even if others succeeded.

One devp per device. Every pass (`run`, `restore`, `unlink --missing`, hook registration)
takes an OS advisory lock, `run.lock` in the config directory, released when the process
ends. While another pass holds it, a scheduled `run --daemon` or a hook registration skips
with one info line naming the holder (pid, version, since) and exits `0`; an interactive
`run`, `restore`, `unlink`, `link`, `undo`, `init`, `config set`, the `config` wizard,
`doctor --fix` or `caches clear` prints the same facts and exits `1`, so wait for the other
pass and run it again. Read-only commands never wait, and `status` and `update` skip their own
bookkeeping write and exit `0`. `registry.json` carries a
`written_by` field with the devp version that last wrote it; a devp older than that refuses to
write and exits `1` with "registry.json was written by devp X, this is Y; update this install
or remove it, see devp doctor". `devp doctor` lists every devp install: several distinct
versions are a warning (exit `0`) naming each path, the scheduled task's target and the hook
shims' target. Remove the extras yourself; devp never deletes a binary.
