# `dev-prune` & `devp` Complete CLI Command Reference

`dev-prune` (executable via its shorthand alias **`devp`**) provides a full set of subcommands, global flags, configuration options, and status shortcuts for universal workspace maintenance.

---

<p align="center">
  <img src="../assets/github-readme-banner.png" alt="dev-prune — space back, nothing you can't rebuild" width="800" />
</p>

---

## ⚡ Two Names for One Binary

`devp` is **not** a shell alias, a PowerShell profile function or a `doskey` macro — it is
a second executable sitting next to `dev-prune`. Both names behave identically and can be
used interchangeably in any terminal:
```bash
dev-prune status
devp status
```

Every channel ships both names as real files: the release archives, the npm and PyPI packages, and two build targets for `cargo install`. The installers put the pair in the dev-prune `bin` directory and put that directory on your `PATH`, so both names work in every shell — cmd, PowerShell, bash, fish, an IDE terminal, a scheduled task — without a profile alias that has to be re-sourced. dev-prune keeps that pair in step, refreshing `devp` whenever it no longer matches, so an upgrade cannot leave it running the previous version.

It never writes a second executable beside the binary you ran unless you ask: `dev-prune setup` and `devp doctor --fix` do that, nothing else does. If a manual install left you with `dev-prune` but no `devp`, `devp doctor` says so and names the command that fixes it.

---

## 🔤 How arguments are read

Before clap parses anything, [`normalize_args()`](../src/lib.rs) rewrites the argument
vector so that the phrasings people actually type resolve to the real subcommand. This is
the only rewriting that happens; nothing else about your arguments is second-guessed.

```mermaid
flowchart TD
    Argv(["std::env::args()"]) --> V{"exactly one arg,<br/>-v / -V / --version?"}
    V -->|Yes| Ver["print the environment audit<br/>exit 0"]
    V -->|No| H{"-h, --help or help anywhere,<br/>or no args at all?"}
    H -->|Yes| Ban["print the banner, then continue"]
    H -->|No| Lower
    Ban --> Lower{"no args at all?"}
    Lower -->|Yes| AsIs["hand argv to clap unchanged"]
    Lower -->|No| Case["lowercase argv[1]<br/>only if it is not a flag"]
    Case --> R1{"argv[1] is daemon / hook / icon?"}
    R1 -->|Yes| Ins["insert 'config' before it<br/>devp hook install → devp config hook install"]
    R1 -->|No| R2
    Ins --> R2{"argv[1] is status and the<br/>last word is daemon or hook?"}
    R2 -->|Yes| Sw["devp status PATH hook<br/>→ devp config hook PATH status"]
    R2 -->|No| R3{"argv is config PATH daemon|hook ...?"}
    R3 -->|Yes| Sw2["devp config PATH hook ACTION<br/>→ devp config hook PATH ACTION"]
    R3 -->|No| Out(["clap parses the result"])
    Sw --> Out
    Sw2 --> Out
    AsIs --> Out
```

Practical consequences:

- `devp STATUS`, `devp Status` and `devp status` are the same command. Only the
  subcommand word is lowercased — paths and values keep their case, which matters on
  case-sensitive filesystems.
- `devp hook install` and `devp config hook install` are the same command, and so are
  `devp status ~/proj hook` and `devp config hook ~/proj status`.
- An unrecognised subcommand is **not** guessed at. It reaches clap and exits `2`.

---

## 🚩 Global Flags

| Flag | Short | Description |
| :--- | :---: | :--- |
| `--dry-run` | | Simulate pruning without deleting files or running lockfile updates |
| `--ignore-idle` | | Prune repositories you are still working in. Lifts the idle-day threshold and **nothing else** — lockfile verification, `ignore.devprune.json`, `"ignore": true`, the size floor, symlink refusal and nested-repository refusal all still apply |
| `--force` | | Deprecated spelling of `--ignore-idle`. Still accepted. Prints the rename note and, because nobody types it for fun, the full list of the seven reasons a directory gets skipped and how to fix each one |
| `--yes` | `-y` | Bypass interactive confirmation prompts |
| `--help` | `-h` | Print help information |
| `--version` | `-V` | Display rich version, system architecture, and PATH audit details |

`--force` was renamed because the word promised something it never delivered: it reads
like "override the safety checks", and it only ever skipped the idle-day wait. No flag
bypasses lockfile verification, and none ever will.

Wherever a command takes `[PATH]`, a `.` means the current working directory — and it is
the default for `init`, `link`, `unlink`, `restore` and `config project`, so `devp link`
and `devp link .` are the same command. `devp run` is the deliberate exception: with no
path it runs across *every* registered repository, so pruning one project has to be asked
for by name. A leading `~` is expanded by dev-prune itself rather than by the shell, which
means `devp init ~/Code` works identically in bash, PowerShell and cmd, and keeps working
when the argument is quoted.

---

## 🔢 Exit Codes

| Code | Meaning |
| :---: | :--- |
| `0` | Success. A prune that deleted nothing because nothing was idle is a success, and so is a cancelled TUI selection. Also used when output is piped into a reader that closes early (`devp status \| head`). |
| `1` | The command failed. The reason is printed to stderr. That includes an interactive `run`, `restore` or `unlink --missing` that finds another pass already running, and any write refused because `registry.json` was written by a newer devp. |
| `2` | The arguments were not usable — unknown subcommand, missing value, invalid action word. |

---

## 📜 Long output and terminal links

When a report is longer than the terminal is tall, devp opens it in a small full-screen
view that starts at the first line, instead of leaving you at the last screenful. The
view draws a scrollbar, shows `More below` while there is more and `End` at the bottom,
and moves only when you ask it to. A report that fits is printed exactly as before.

| Key | Action |
| :--- | :--- |
| `j` / `↓` / `Enter` | Down one line |
| `k` / `↑` | Up one line |
| `Space` / `PgDn` / `f` | Down one page |
| `b` / `PgUp` | Up one page |
| `g` / `Home` | Jump to the top |
| `G` / `End` | Jump to the bottom |
| `q` / `Esc` / `Ctrl-C` | Close the view |
| Mouse wheel | Scroll three lines per notch, wherever the pointer is. Clicks do nothing |

The wheel is off when `DEV_PRUNE_NO_MOUSE` is set (see `devp status`), and the terminal is
handed back on every way out of the view.

It applies to reports only: `--help`, `history`, `scores`, `stats`, `man`, `doctor`,
`trust`, `caches`, `installs`, `setup --status`, `run --dry-run`, `config show` and
`config recommended`. A command that asks a question, draws its own view (`status`, the
configurator), writes a file or deletes something is never paged. `--json`, `--quiet`,
`--daemon` and `--yes` are never paged, and neither is output that is piped or
redirected. Set `DEV_PRUNE_NO_TUI` to any value to turn the view off and get plain
output.

An address in the output (the repository URL in the credit line and on the `config`
declaration screen) is a clickable link on terminals known to draw them. Others get the
same visible text. `FORCE_HYPERLINK=1` forces links on and `FORCE_HYPERLINK=0` forces
them off; output that is not a terminal never carries them.

---

## 💻 Subcommands

This reference is also built into the binary: `devp <command> --help` prints the
long-form help for any command — the full description plus worked examples — and it
goes all the way down (`devp config hook --help`, `devp config get --help`, …). `-h`
prints the short version, `devp help <command>` is equivalent to `--help`.

### 1. `devp init [PATHS...]`
- **Aliases**: `scan`, `onboard`
- **Description**: Crawls the provided directory trees (defaults to current directory `.`, max depth 8) for valid Git repositories and registers them in `~/.config/dev-prune/registry.json` (`%APPDATA%\dev-prune\` on Windows, `~/Library/Application Support/dev-prune/` on macOS). It then runs the same integration pass as [`devp setup`](#11-devp-setup---status) — though only on a machine that has said yes to the first-run setup: `devp init` was typed to register repositories, not to install a scheduler, so before that yes it registers and installs nothing else — installing anything missing and reporting anything it skipped, and checks for a newer release the same way [`devp update`](#10-devp-update---offline----install----channels) does.

  A bulk scan skips any repository holding an `ignore.devprune.json`, so a repository can decline before it is ever registered rather than only at prune time. [`devp link`](#2-devp-link-path) still registers such a repository, because naming one repository is not a bulk scan.
- **Environment**:
  - `DEV_PRUNE_CONFIG_DIR` — relocates the whole config directory (settings, `registry.json`, undo and prune history) for that invocation. Every command honours it; it exists for test suites and sandboxes that must not read or write the real one.
- **Flags**:
  - `--auto` — work the paths out instead of being told them, and register everything found. `PATHS` is ignored. Three sources: the parent directory of every repository already registered (which is how registering one project finds the rest of the workspace around it), the workspace you are standing in, and the conventional code directories under your home directory (`~/Code`, `~/Projects`, `~/Documents/GitHub`, `~/source/repos`, `~/go/src` and similar). Roots contained in another root are dropped, so a tree is walked once; the home directory itself is never a root, because scanning it means walking every cache on the machine. This is the form to use when nobody has said where the code is — an AI assistant setting the tool up, or a machine whose repositories you would rather not list by hand. The scheduled background pass does the same thing on its own while `auto_discover` is on.
- **Examples**:
  ```bash
  devp init ~/Code
  devp init /path/to/project1 /path/to/project2
  devp init --auto --dry-run    # what would it find?
  devp init --auto              # register all of it
  ```

---

### 2. `devp link [PATH]`
- **Description**: Registers a single Git repository for pruning (defaults to current directory `.`).
- **Flags**:
  - `--quiet` — print nothing, and skip repositories whose `.devprune.json` sets `disable_hooks`. This is the form the global Git hook invokes; it exists so a hook firing inside someone's commit never writes to their terminal or registers a workspace that opted out.
- **Moved repositories are reconnected.** Registering a repository records its root commit. If an entry whose path no longer exists carries the same root commit, that entry *is* this repository at its old location: `link` and `init` take it over — its `added_at`, prune history, lifetime total, idle override and disabled state all move across — and remove the dead row instead of leaving it beside a second entry starting from zero. Two missing entries sharing one root commit are clones rather than a move, so nothing is adopted and dev-prune says so. Entries registered before 1.4.0 have no root commit recorded; running `devp init` over your code directory once records them all.
- **Examples**:
  ```bash
  devp link
  devp link /path/to/my-repo
  ```

---

### 3. `devp unlink [PATH]`
- **Description**: Removes a repository from the `dev-prune` registry. Does **not** delete any workspace files on disk.
- **Flags**:
  - `--missing` — remove every registered path whose directory no longer exists, instead of one named repository. Clones that were deleted, drives that were reformatted and workspaces that were moved all leave entries behind; [`devp doctor`](#12-devp-doctor-path---fix) counts them in a single warning and sends you here rather than printing one `devp unlink` line per dead path. Conflicts with `PATH`. Left alone, an entry missing for 30 days is also dropped automatically by `devp run`, `devp status` and `devp doctor --fix`, but never while its drive or share is absent; this flag is the way to clear them now. A repository on a drive that is not connected, or on a letter that now belongs to a different volume, is **inactive**, not gone: `--missing` leaves it in the registry and prints one line saying so. `devp unlink <path>` removes such an entry on purpose. The check runs per volume in parallel, so one slow network share does not hold up the rest.
- **Examples**:
  ```bash
  devp unlink
  devp unlink /path/to/my-repo
  devp unlink --missing
  ```

---

### 4. `devp undo`
- **Description**: Reverts the most recent `init` or `link` registration action.
- **Off the front page since 1.17.0**: it no longer appears in `devp --help` or in shell
  completions, because it covers ground [`devp restore`](#9-devp-restore-path---last-run) also
  covers. It works exactly as before and stays documented here and in `devp man undo`;
  actual removal is a breaking change and waits for 2.x.
- **Examples**:
  ```bash
  devp undo
  ```

---

### 5. `devp run [TARGET_PATH]`
- **Description**: Executes a prune pass across all registered repositories or a specific target repository path.
  1. Checks for 0ms fast-path `ignore.devprune.json` file.
  2. Evaluates repository inactivity (`git log` commit history + source `mtime` modification timestamps).
  3. Discovers every package-manager project in the repository — the root and up to `scan_depth` levels below it (six by default).
  4. Pre-verifies required package manager binaries (`npm`, `pnpm`, `uv`, `cargo`, `go`, etc.).
  5. Calculates reclaimable disk space and launches interactive selection TUI (unless `-y` is passed). The mouse works there too: a click moves the cursor to a row, a double click toggles its mark (the same as `Space`), and the wheel moves the cursor three rows at a time. See `DEV_PRUNE_NO_MOUSE` under `devp status`.
  6. Enforces two-tier lockfile safety with configurable command timeout (`command_timeout_secs`).
  7. Safely removes the directories each matching adapter owns (`node_modules`, `.venv`, `vendor`, `Pods` and the rest — one set per package manager, thirty-eight of them).
  8. Only with `cache_auto_trim` on: after the prune, empties the Go build cache or the ccache cache if it is over `cache_limit_gib` ([details](#7-devp-caches---volume-volume---json--devp-caches-clear-manager)). `--dry-run` lists what it would empty and clears nothing. With `--json` the document gains a `cache_trim` key (see below).

  **A targeted run confirms first.** `devp run <path>` prunes that one repository
  without registering it — and before deleting anything it lists every directory that
  would go, each with its size and the total, and asks. Everything on that list is
  rebuilt from a lockfile, and `devp restore <path>` brings it back. `--yes` answers
  the question for you, `--dry-run` stops after the analysis, and without a terminal
  on stdin nothing is deleted: dev-prune names `--yes` and exits with an error rather
  than guessing. Setting `require_confirmation` to `false` turns the question off, and
  the installed scheduler always passes `--yes`, so a pass that runs on its own never
  waits on a prompt.

  **One pass at a time per device.** Every pass takes an OS advisory lock on `run.lock` in the
  config directory, released by the operating system when the process ends, so a crash never
  leaves it stuck. If another pass holds it, a scheduled run (`--daemon`) and a hook
  registration print one info line naming the holder (pid, devp version, since when) and exit
  `0`. An interactive `devp run` prints the same facts and exits `1`: wait for the other pass to
  finish, then run it again. `devp config set`, `config recommended`, `link`, `unlink`, `undo`,
  `init`, `doctor --fix`, the `devp config` wizard (when it saves) and `caches clear` take the
  lock the same way, because they rewrite `registry.json` or empty a cache that a running pass
  also touches. `devp status` and `devp update` only skip their own bookkeeping (healing moved
  repositories, the release-check stamp) and still exit `0`. Read-only commands never take or
  wait for the lock. See
  [One devp per device](BACKGROUND_AUTOMATION.md#one-devp-per-device).
- **Flags**:

  | Flag | Meaning |
  | :--- | :--- |
  | `--only <ADAPTERS>` | Restrict the pass to a comma-separated list of package managers |
  | `--skip <ADAPTERS>` | Exclude a comma-separated list of package managers |
  | `--min-size <MIB>` | Ignore bloat directories smaller than this, overriding `min_size_mb` for the run |
  | `--except <REPOS>` | Prune every registered repository *except* these (comma-separated) |
  | `--daemon` | Mark this as the scheduled background pass; repositories that set `disable_daemon` are skipped. Set by the installed scheduler |
  | `--json` | Emit one machine-readable document instead of the human report |
  | `--explain` | Explain every decision instead of pruning: each repository and directory with the reason it would or would not be touched. Read-only |

  `--explain` reports the states a normal pass keeps quiet about — a repository still
  active (with how many days ago the last activity was, against the threshold), one
  opted out, a directory under the size floor — alongside what would be pruned. It
  verifies nothing and deletes nothing, always exits `0` when the analysis itself ran,
  and cannot be combined with `--json` (whose `--dry-run` document already carries every
  status). It composes with a target path and with `--only`/`--skip`/`--min-size`/
  `--except`/`--ignore-idle`, so "why did that repo not prune?" is answerable one flag
  at a time.

  Adapter names are `npm`, `pnpm`, `yarn`, `bun`, `deno`, `uv`, `venv`, `pycache`, `poetry`,
  `pdm`, `pipenv`, `pixi`, `go`, `composer`, `bundler`, `cocoapods`, `mix`,
  `terraform` — plus `cargo`, `gradle`, `maven`, `swift`, `dart`, `mix_build`, `vcpkg`,
  `cmake_build`, `dotnet_build`, `godot`, `unity`, `unreal`, `defold`, `cocos`, `zig`,
  `stack`, `cabal`, `sbt`, `nx_turbo` and `platformio`, which are opt-in (see below). An unrecognised name is an error
  listing the valid ones rather than a silently empty pass, and `--only` and `--skip`
  cannot be combined. A name listed in `disabled_adapters` is gone from that set
  entirely, and `--only <that name>` prunes nothing.

  `bundler` and `pipenv` claim only the install inside the repository —
  `vendor/bundle` after `bundle config set path vendor/bundle`, and `.venv` under
  `PIPENV_VENV_IN_PROJECT`. Both tools default to a shared store under your home
  directory, which dev-prune never touches: that is where other projects' dependencies
  are installed, not a cache, so neither a prune nor `devp caches` goes near it.
  `composer` declines `vendor/` outright when a `vendor/bundle` is inside it: deleting
  it would take gems with it under a proof that says nothing about them.

  `pixi` claims the `.pixi/` environments beside a `pixi.toml`, a `pixi.lock`, or a
  `pyproject.toml` carrying a `[tool.pixi` table. Verification reads `pixi.lock` and
  nothing else: the file must carry its `version:` and record at least one conda or
  PyPI package. `pixi lock --check` is deliberately not run, because it can re-solve
  the environment over the network in the middle of a delete pass; a lockfile that
  fails the read is refused with `pixi lock` named as the fix. Restore is
  `pixi install`.

  `terraform` claims `.terraform/providers` and nothing else under `.terraform/`.
  The sibling directories are not bloat: `environment` records the selected workspace,
  and losing it silently returns you to `default` — the next `apply` then targets the
  wrong environment. `terraform.tfstate` is the backend's initialisation record, and
  `modules/` is fetched from module sources that `.terraform.lock.hcl` says nothing
  about. Providers are the bulk anyway, and the lock file proves those exactly.

  **Cargo, Gradle, Maven, SwiftPM, Dart, Mix's build tree, vcpkg, CMake's build tree,
  .NET's `bin/`+`obj/`, the game-engine caches (Godot, Unity, Unreal, Defold, Cocos
  Creator), Zig, Haskell's Stack and Cabal trees, sbt, the Nx and Turborepo task
  caches and PlatformIO are opt-in adapters.**
  `devp config set enable_cargo true` / `enable_gradle true` /
  `enable_maven true` / `enable_swift true` / `enable_dart true` /
  `enable_mix_build true` / `enable_vcpkg true` / `enable_cmake_build true` /
  `enable_dotnet_build true` / `enable_godot true` / `enable_unity true` /
  `enable_unreal true` / `enable_defold true` / `enable_cocos true` /
  `enable_zig true` / `enable_stack true` / `enable_cabal true` /
  `enable_sbt true` / `enable_nx_turbo true` / `enable_platformio true` turns each on; until then the adapter is
  invisible everywhere — `status`, `run`, `--only cargo` all behave as if it did not
  exist. They are off by default because of what it costs to get their directories back,
  not because of any doubt that they come back: `target/`, `build/`, `.gradle/`,
  `.build/`, `_build/`, `vcpkg_installed/` and a configured CMake build tree are
  compiler output, so they
  return by *recompiling from the sources in the repository* rather than by
  re-downloading, and a large workspace can spend minutes doing that where a dependency
  reinstall spends seconds. For the same reason they answer to their own idle threshold:
  `build_idle_days` (45 by default) is applied as `max(build_idle_days, idle_days)`,
  so a repository must be idle much longer before its build directories go than before
  its dependency directories do. Recoverability is proved by the build manifest
  (`Cargo.lock`, `pom.xml`, `build.gradle`/`settings.gradle`, `Package.swift`,
  `pubspec.lock`, `vcpkg.json`, `CMakeLists.txt`, `project.godot`,
  `ProjectSettings/ProjectVersion.txt`, the `.uproject`, `game.project`, Cocos Creator's
  `package.json`, `build.zig`, `stack.yaml`, `cabal.project`, `build.sbt`, `platformio.ini`) being present
  and readable — for
  cargo, `cargo metadata --locked`; for the rest, no network command runs at all. vcpkg
  asks one thing more, because every vcpkg *port* also ships a `vcpkg.json`: the manifest
  has to declare a non-empty `dependencies` list, or there is nothing an install would
  put back. `cmake_build` never decides from a directory's name. `cmake` writes a
  `CMakeCache.txt` at the top of every build tree it configures and nobody writes one by
  hand; that file records `CMAKE_HOME_DIRECTORY`, the source directory the tree was
  configured from. A directory is claimed only when it carries that file, the recorded
  source directory still exists, still holds a `CMakeLists.txt`, and sits inside this
  repository — so a `build/` you filled by hand is never touched. The search stops
  descending at the first cache it finds, so the sub-builds `FetchContent` and CPM leave
  under `build/_deps/` go with the tree that configured them, and it reaches three levels
  down because Visual Studio's CMake integration configures into `out/build/<preset>/`. `godot` is
  the one whose directories come back by re-importing rather than recompiling: `.godot/`
  (and `.import/` on Godot 3) hold the editor's imported-resource cache, claimed only
  beside a readable `project.godot` that carries a `config_version=` line, and the editor
  rebuilds them from your assets the next time it opens the project (`godot --headless
  --import` does it without the window on 4.x). The other four engines follow the same
  re-import pattern with their own proofs. `unity` claims `Library/` and `Temp/` only
  beside a `ProjectSettings/ProjectVersion.txt` carrying an `m_EditorVersion:` line, and
  refuses the whole project while `Temp/UnityLockfile` exists: that file is the open
  editor's lock, and deleting `Library/` under a running editor corrupts the import in
  progress. `unreal` claims `DerivedDataCache/` and `Intermediate/` beside a `.uproject`
  that parses as JSON with a `"FileVersion"` key; `Saved/`, `Binaries/` and `Content/`
  are never claimed, and because Unreal has no lockfile at all, `devp doctor` says so
  rather than guessing at one. `defold` claims `build/` beside a `game.project` carrying
  a `[project]` section, and never `.internal/` or `assets/`. `cocos` reads the
  `package.json` and claims `library/` and `temp/` only when it names Cocos Creator (a
  `"creator"` key, or a `cocos-creator` engine line on 2.x), so a plain Node project
  keeps its `package.json` to the npm adapter, and never the exported `build/` output.
  `zig` claims `.zig-cache/` and `zig-cache/` (the 0.12 and pre-0.12 spellings) plus
  `zig-out/` beside a `build.zig` that declares a `pub fn build` — `zig-out/` is
  included because it is the build system's own install prefix, populated by the steps
  `build.zig` declares, so `zig build` puts all three back. `stack` claims
  `.stack-work/` beside a `stack.yaml` that names its `resolver:` (or the newer
  `snapshot:`) — the snapshot pin is what makes the rebuild reproducible. `cabal`
  claims `dist-newstyle/` beside a `cabal.project` that declares its `packages`; a
  directory holding only a `*.cabal` file with no project file is deliberately left
  alone, and a Stack project wrapping the same `.cabal` files is claimed by the stack
  adapter instead. `sbt` claims `target/` and `project/target/` beside a `build.sbt`
  that carries at least one setting (or whose `project/build.properties` pins
  `sbt.version`); sub-project `target/` trees are not walked for, and a Maven or
  Gradle build in the same repository keeps its own `target/`/`build/` because each
  directory is claimed once, by the first adapter that owns it. `nx_turbo` is the one
  adapter here that claims a task cache rather than a compiler's output: `.nx/cache` and
  `.nx/workspace-data` beside an `nx.json`, and `.turbo/cache` beside a `turbo.json` or
  `turbo.jsonc`, all of which the next `nx <target>` or `turbo run <task>` refills by
  running the tasks again. The config file has to be tracked in git, a JavaScript
  lockfile (`package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `bun.lockb` or `bun.lock`) has to sit
  beside it, and no file under a claimed directory may be tracked; a git that cannot
  answer refuses too. Only those three directories are claimed:
  everything else under `.nx/` or `.turbo/` (`.nx/installation`, `.turbo/config.json`)
  is left alone, symlinked
  directories are skipped, and build output such as `dist/` is not part of it. Neither
  `nx` nor `turbo` needs to be installed, and nothing is executed during the proof.
  `platformio` claims
  `.pio/build/` beside a `platformio.ini`, and `.pio/libdeps/` too only when that file
  declares `lib_deps`; `.pio/` itself and the legacy `.pioenvs/`/`.piolibdeps/` are
  never claimed. It asks Git two questions and refuses when either answer is no or
  cannot be had: `platformio.ini` must be tracked, and nothing may be tracked under the
  claimed directories. Nothing runs. PlatformIO has no lockfile, so a `lib_deps` entry
  with no pinned version can come back as a newer release; `pio run` rebuilds the
  build tree and `pio run` or `pio pkg install` reinstalls the libraries.
  User-home caches (`~/.cargo`, `~/.m2`, `~/.gradle`) are never touched; those
  belong to `devp caches`.

  **Any one adapter can wait longer still.** `devp config set adapter_idle_days
  cargo=90,npm=30` gives a named adapter its own window, applied as
  `max(idle_days, build_idle_days, adapter_idle_days[name])` — a floor, never a bypass,
  so no per-adapter number can make dev-prune touch a repository the global window
  still considers active. `devp config set adapter_idle_days -` clears the map, and
  `devp config wizard` edits it as a column beside the adapter checklist, where a
  language heading sets the same window for every adapter under it at once.

  `--except` is the safe spelling of "clean up but keep the API project". Each entry
  matches a registered repository by full path, by directory name, or case-insensitively
  with any trailing slash ignored, and a leading `~` is expanded — a comma-separated list
  arrives as one argument, so no shell would expand a `~` sitting inside it. An excluded
  repository is never verified, never deleted and never restored, which is the difference
  between skipping it and pruning it and downloading it all back. The same shape is
  available interactively: `devp status` → `p` pre-selects every candidate, and `Space`
  deselects the one you are keeping.
- **Examples**:
  ```bash
  devp run --dry-run
  devp run
  devp run ~/Code/MyProject
  devp run --ignore-idle -y
  devp run --except api-service,~/Code/playground
  devp run --only cargo,uv --dry-run
  devp run --skip venv --min-size 50
  devp run --json --dry-run
  devp run --explain
  ```

Directories are reported by their path relative to the repository root, so a monorepo
reads unambiguously:

```
  • MyMonorepo → frontend/node_modules (412.7 MiB) [pnpm]
  • MyMonorepo → services/api/.venv (188.2 MiB) [uv]
  • MyMonorepo → tools/cli/target (1.41 GiB) [cargo]
```

**One request, once.** After a `devp run` or `devp caches clear` that freed space, on a
terminal and not in a script, dev-prune prints one line asking for a star on GitHub. It
says so once per machine (the marker is `star-suggested` in the config directory), never
in a scheduled pass, a pipe, `--json`, `--yes` or `--dry-run`, and never when
`recommendations` is `false`. It opens nothing and contacts no one.

---

### 6. `devp status [--top N] [--drift] [--json]`
- **Description**: Displays an interactive Ratatui terminal dashboard summarizing registered repositories, status (Candidate, Active, Ignored, No Bloat, Path Missing, Unreadable `.devprune.json`), reclaimable space, and last activity date. A repository whose `.devprune.json` does not parse is reported as such rather than as a candidate — `devp run` refuses to touch it, and the dashboard says the same thing.
- **Inactive repositories**: a repository whose drive is not connected is **inactive**. It is not scanned and is listed after the dashboard, one group per drive (`Inactive (drive E: not connected): 3 repositories`). It is never pruned, never dropped from the registry, and never starts the 30-day missing clock; when the drive returns it is ordinary again with its history untouched. The registry records each repository's volume identity the first time it sees it (serial number and file system on Windows, filesystem UUID on Linux, volume UUID on macOS), so a drive that comes back under a different letter or mount point is recognised and its entries are re-pointed with history, idle overrides and the enabled flag intact (`auto_follow_drives`, on by default, turns that off); a path that now belongs to a different volume is inactive too, never healthy. A filesystem with no UUID, and a network share, have no identity: they go inactive when unmounted and are not followed if they return elsewhere. A repository with no recorded volume is inactive only while its drive is absent. Just before each repository is pruned (and before a restore writes into it) the drive is asked again; if it is not the recorded one the repository is skipped with `drive for <repository> changed or is no longer connected, skipped`, which is not an error and does not change the exit code. A path under `\\wsl$` or `\\wsl.localhost` is never registered, scanned or pruned by a Windows devp ([where to run it](BACKGROUND_AUTOMATION.md#where-dev-prune-should-run)).
- **Environment**:
  - `DEV_PRUNE_SCAN_THREADS` — overrides the status scan's thread count (clamped to 32; `1` forces a sequential scan). The automatic figure suits local disks; raise it on a network filesystem, where the scan waits on latency rather than on the CPU, and set it to `1` on a spinning disk, where fewer threads means less head thrashing and a genuinely faster scan. `devp caches` reads it too, but by default it uses only four to six threads for its walks, because those are metadata calls that more threads do not overlap.
  - `DEV_PRUNE_NO_MOUSE`: set to any value to turn mouse support off in the dashboard, the `devp run` picker and the long-output viewer. Mouse support needs the terminal to hand every click to `devp`, and while it does the terminal cannot select text by itself: to copy a path out of the dashboard, hold the terminal's bypass modifier (usually `Shift`) while dragging, or set this variable and keep the keyboard-only view. The terminal is released again on every way out of the view, including an error or a panic.
- **Interactive TUI Keybindings**:
  | Key | Action |
  | :--- | :--- |
  | `↑` `↓` / `k` `j` | Move the selection |
  | `←` `→` | Scroll the table sideways one column, when the terminal is too narrow for all of them. The table's frame says how many columns are hidden on each side (`← 1 more  |  2 more →`) |
  | `PgUp` `PgDn` | Jump ten rows |
  | `Home` `End` / `g` `G` | Jump to the first or last row |
  | `s` | Cycle the sort: relevance, size, longest idle, name |
  | `f` | Cycle the filter: all, candidates, has bloat, problems |
  | `/` | Search paths and adapter names; `Enter` keeps the query, `Esc` clears it |
  | `p` | Enter Prune-Select mode, with every candidate **on screen** pre-selected. On a machine where nothing is past the idle threshold it opens with nothing checked and says so — use `Space` to pick the repositories you are still working in |
  | `Space` | Toggle the current row (Prune-Select mode). Accepts any repository with something to reclaim, including an *active* one that is only short of the idle threshold; rows that a prune could not deliver say why instead |
  | `a` | Toggle every candidate on screen (Prune-Select mode). Candidates only — an active repository is checked one row at a time, because `Enter` prunes immediately |
  | `Enter` | Prune the selected repositories (Prune-Select mode) |
  | `i` | Ask, then toggle `ignore` in the repository's `.devprune.json`; `y` or `Enter` confirms, any other key cancels, and the table refreshes immediately. A repository held by a legacy `ignore.devprune.json` marker is offered "stop ignoring", and confirming removes the marker too. Inert where a committed `project.devprune.json` sets `ignore` — that file wins, so edit it instead |
  | `Tab` | Hide or show the inspector pane |
  | `Esc` | Leave Prune-Select mode, or exit from the browse view |
  | `q` / `Ctrl-C` | Exit the dashboard |

  Mouse (off with `DEV_PRUNE_NO_MOUSE`):
  | Mouse | Action |
  | :--- | :--- |
  | Click a row | Select it, and give the arrow keys back to the list. Clicking the column header, a border or empty space does nothing to the selection |
  | Click inside the inspector | Give it the arrow keys, the same as `Tab` (only where there is more to scroll to) |
  | Double click a row | Toggle it, the same as `Space` (Prune-Select mode only; in Browse mode it just selects, so the mouse can never start a prune) |
  | Wheel over the table | Move the selection three rows, stopping at the first and last row |
  | Sideways wheel, or `Shift` with the wheel, over the table | Scroll the columns one at a time, the same as `←` `→` |
  | Wheel over the inspector | Scroll the inspector three lines |

  A double click is two clicks on the same row within 400 ms. The mouse is ignored while an `i` is waiting for its `y`.

  Choosing an active repository here does the same thing `devp run --ignore-idle` does:
  the idle threshold is a default, and the dashboard shows how long each repository has
  been idle so the choice is an informed one. Nothing else is waived — lockfile
  verification runs on every directory, and a repository whose lockfile cannot be
  trusted is refused with the reason printed.

  The sort, the filter and the search change only what is *displayed*. A repository
  checked for pruning stays checked when a filter hides it, and the counts in the header
  are always over the whole registry — so a filtered dashboard can never make a machine
  look tidier than it is.

  The inspector pane shows the selected repository in full: per-directory sizes,
  root-commit identity, idle window, last prune, lifetime space saved, detected adapters,
  a sparkline of its commits over the last 26 weeks, and the five largest entries inside
  its bloat directories. It also says, in a sentence, why a prune would leave the
  repository alone, which lockfiles it found, which drive it lives on, how long it has
  been missing if its folder is gone, and the `devp restore` command that puts back what
  a prune removed. All of it is in `--json` too ([the keys](#devp-status---json)).
  A repository Git refuses to read because another account owns the folder is shown as
  blocked rather than as prunable, with [`devp trust --fix-ownership`](#18-devp-trust---json---fix-ownership)
  as the way out. It sits beside the table on a terminal at least 110 columns
  wide, below the table on a narrower one at least 34 rows tall, and is left out on
  anything smaller. The commit history and the largest entries are read on a background
  thread, one repository at a time and only while the pane is on screen, so moving the
  selection never waits on a large `node_modules`.

  The terminal is restored on every exit path, including an error or a panic inside the view.

  Every column is sized to what it holds. On a terminal too narrow for all of them, a
  column is shown whole or not at all, and the row number and repository name stay put;
  `←` and `→` move the others into view.

  The header shows two totals, not one. **Ready now** is what a prune would reclaim
  today — the sum over the repositories that are actually idle enough to be candidates.
  **Reclaimable in all** counts every dependency directory in the registry, including
  the project you worked in this morning. Both are always over the whole registry,
  never over the filtered view.

  The scan behind the dashboard sizes every dependency tree in every registered
  repository, so on a large registry it takes a few seconds. It runs across several
  threads and reports a progress bar while it does; `--json` produces the document and
  nothing else.

  With no TTY — piped, redirected, or run from a scheduler — `devp status` prints a plain
  table instead of entering the TUI. `--json` replaces it with a machine-readable document
  and makes no changes of any kind.

  Sizes are what deleting the directory actually gives back. For most managers that is
  the folder's apparent size, but pnpm and bun hardlink packages out of a global store
  (on Windows too — NTFS hardlinks, whenever store and project share a volume), so most
  of a pnpm `node_modules` is not freed by deleting it: the store keeps the bytes. Those
  shared bytes are measured per file via the link count and excluded from every
  reclaimable and freed figure; the plain table, the run report and `--json`
  (`shared_bytes`) say how much was excluded and why. A pnpm install that *copied* —
  store on another volume, a filesystem without hardlinks — has no external links, so it
  still counts in full. This is also why `pnpm install` after a prune is fast.
- **Restore cost**: above the table, once this machine has measured it, `status` also
  answers the question space alone does not — *how long is this to undo*. Every number in
  that line comes from restores timed by [`devp restore --last-run`](#9-devp-restore-path---last-run)
  on this machine, split by adapter, because a `node_modules` and a `target` come back at
  nothing like the same speed. Until a restore has been timed here the line is simply
  absent: there is no built-in table of typical speeds, because that would be a number
  about somebody else's laptop. An adapter that has never been timed here contributes
  nothing and is subtracted from the coverage, so a partial answer says so. The timings
  are three numbers per adapter — sample count, bytes, milliseconds — held in the
  registry and never uploaded; see [`PRIVACY.md`](PRIVACY.md).
- **Tools**: a repository whose root holds `graphify-out/` or `.understand-anything/`
  (graphify's and understand-anything's own output) gets a line naming the tool and its
  size, in the header (TUI) or its own block after the totals (plain table and
  `--json`'s `tools` array). Report-only: no lockfile proves either can be rebuilt
  without re-running the tool's own extraction passes, LLM calls included, so neither is
  ever added to a reclaimable total or offered to `devp run`.
- **Flags**:
  - `--top <N>` — list only the `N` repositories with the most reclaimable space. On a
    machine tracking a hundred repositories the handful worth pruning are otherwise pushed
    off the screen. The survivors stay in the dashboard's usual order, so the list reads as
    a shorter version of the full one rather than a re-sorted one. **The totals above the
    table are unaffected** — they are computed over every registered repository, so
    `--top 5` cannot make a machine look tidier than it is. Applies to the TUI, the plain
    table and `--json` alike; in JSON the trim is reported as a top-level `"top"` field.
  - `--drift` — replace the dashboard with the lockfile-drift report: every registered
    repository, checked for environments holding packages their lockfile never recorded
    (an `npm install --no-save`, a bare `pip install` into a pinned venv, an ad-hoc
    `uv pip install`). This is the same comparison a prune *refuses* on, run early and as
    a pure read — no package manager is executed and nothing is written. Each finding
    names the directory, the unrecorded packages, and the one command that records them
    (`npm install <pkg>`, `uv add <package>`, `pip freeze > requirements.txt`). Only the
    adapters that can compare an environment against its lockfile from files alone take
    part — npm, uv and venv; the others stay silent rather than guess. Cannot be combined
    with `--top`: the report is not a repository list, so trimming it would mean nothing.
  - `--json` — emit one machine-readable document instead of the dashboard.
- **Examples**:
  ```bash
  devp status --top 10
  devp status --top 10 --json | jq '.repositories[].path'
  devp status --drift           # what would a prune refuse on, and how do I fix it
  ```
- **Status Shortcuts & Aliases**:
  - `devp status daemon` (alias for `devp config daemon status`): Inspect OS background daemon scheduler status.
  - `devp status hook` (alias for `devp config hook status`): Inspect Git auto-registration hook status.

---

### 7. `devp caches [--volume <VOLUME>] [--json]` / `devp caches clear <MANAGER>`
- **Description**: Finds every package-manager cache and store on the machine, sizes each one, and prints the command that clears it. Largest first, with a total. On its own **it deletes nothing**, and nothing that runs on a schedule empties a cache unless you turn on [`cache_auto_trim`](#7-devp-caches---volume-volume---json--devp-caches-clear-manager); the `clear` subcommand below empties one deliberately, when you type it.
- **Progress while it works**: on a terminal the report shows which cache or repository it is measuring now, how many are done of how many, and the elapsed time, and when one item takes longer than ten seconds the line adds a still-working hint naming it. The slow part is almost always one very large cache, and a counter that has stopped moving looks the same as a hang. The sizing and the repository counting run on several threads. Nothing is drawn under `--json` or when output is piped, so a pipe receives only the document or the table.
- **Why the report itself never deletes**: a cache lives outside every repository and is shared by all of them, so no single lockfile can prove its contents are recoverable — which is the bar every deletion in dev-prune has to clear. It is also what makes [`devp restore`](#9-devp-restore-path---last-run) fast: clearing a cache turns the next reinstall into a download. So a cache is emptied by a command you type, when you want the space more than the speed, or by the one opt-in exception below.
- **A size limit for the harmless caches (opt-in)**: a few caches only ever cost compute time to rebuild and need nothing from you afterwards, and one of them, the Go build cache, once grew to 159 GiB and filled a drive. `devp config set cache_auto_trim true` lets the scheduled pass, and `devp run` when you confirm it (`--yes`, `--json`, or `require_confirmation false`), empty one of those caches when it is over `cache_limit_gib` (a whole number of GiB, 20 by default, at least 1). The limit applies to each cache on its own, not to their total, and exactly at the limit is not over it. Both settings are off or inert by default, and nothing is measured for this step while `cache_auto_trim` is off.
  - **Which caches**: only the Go build cache (`go clean -cache`, rebuilt from source with no network) and the ccache compiler cache (`ccache --clear`, a miss is a recompile). The Go module cache is never on the list (refetching needs the network and a version that has left the proxy cannot be fetched), nor is any download cache (npm, pnpm, yarn, bun, pip, uv, conda and the rest), any cache dev-prune would have to delete as a directory (cargo, sccache), or Maven's repository. Those stay a command you type.
  - **How it clears**: through the same code as `devp caches clear`, with the same per-cache results, so a cache that is only partly cleared is reported as partly cleared, a failure is reported as a failure and never as "Freed" text, and the bytes that really went are added to the "Caches emptied" figure in `devp stats` and `devp history`. A cache that will not clear never fails the pass.
  - **Dry runs**: `devp run --dry-run` prints which caches it would trim and clears nothing. A manual `devp run` that nobody confirmed also only prints them.
  - **Seeing it coming**: with the setting on or off, `devp caches` marks any cache over the limit as plain information, and `devp doctor` mentions an over-limit Go build or ccache cache as a note without changing its exit code.
- **Telling it what nothing needs any more**: beside each manager the report now says how many of your registered repositories actually use it, and what its cache works out to per repository — two repositories sharing a 12 GiB cache is 6 GiB each and worth a look, forty sharing the same 12 GiB is 300 MiB each and is the cache doing its job. A manager no registered repository uses at all is the one case where a count is enough to act on, and [`devp caches clear --unused all`](#devp-caches-clear-manager---over-cap---unused---dry-run---yes---json) empties exactly those. The count ignores whether an adapter is enabled or opted in, because the question is which managers your projects *use*, not which ones a prune pass would touch. It is shown only for the nineteen managers that are also adapter names; the other twelve — `pip`, `conda`, `nuget`, `conan`, `hex`, `playwright`, `puppeteer`, `huggingface`, `cypress`, `electron`, `ccache` and `sccache` — have no adapter of the same name, so dev-prune says nothing about them rather than guessing that `venv` feeds `pip`, or that every `node_modules` on the disk feeds the Playwright browser cache. Nothing is counted at all until at least one registered repository is on disk — an empty registry would make every cache look unused, so `--unused` refuses to run instead.
- **Telling it how big is too big**: a download cache is a bet that re-downloading costs more than the disk it occupies, and the bet stops paying somewhere. `devp config set cache_max_gb default=10` writes that ceiling down in gibibytes — GiB, the unit the report prints — for every manager at once, and `default=10,npm=4` gives one of them a figure of its own; a manager named outright is held to its own number and not also to the default. A manager over its cap is marked in the report — the cap is measured against the manager's whole footprint, so cargo's registry cache and its unpacked sources are weighed together. **Setting one still deletes nothing.** It marks, and [`devp caches clear --over-cap all`](#devp-caches-clear-manager---over-cap---unused---dry-run---yes---json) empties exactly what is marked, when you type it. Empty by default: no cache is too big until you say what too big is. `devp config wizard` sets caps as a column beside the adapter checklist. A value may be written `10`, `10G` or `10GB`.
  - **The suggestion**: when a manager that dev-prune can empty holds more than 20 GiB and no `cache_max_gb` entry covers it, the report ends with a line naming it and the command that adds a 10 GB cap. The command carries every ceiling already set, because `config set` replaces the whole list, so a cap you chose by hand is never lost. Turning `recommendations` off silences the suggestion.
- **The pnpm store that `pnpm store path` never mentions**: pnpm hardlinks its store into every `node_modules` it fills, and a hardlink cannot cross a filesystem — so projects on a drive that is not your home directory's get a store of their own at the root of *that* filesystem: `V:\.pnpm-store` on a second Windows drive, `/mnt/data/.pnpm-store` on Linux, `/Volumes/Work/.pnpm-store` on an external macOS volume. It is not a Windows idea — it is wherever a developer keeps projects off the system disk. `pnpm store path` only ever answers for the filesystem it is run on, so a machine-wide report asked from your home directory sees the small store beside it and misses the multi-gigabyte one holding your actual projects. dev-prune therefore looks for a store at the root of every filesystem that holds a registered repository, plus the one you are standing in, and gives each its own row. `pnpm store prune` acts on the filesystem it is run on too, so that row names the store in the command it prints — `pnpm store prune --store-dir <path>` — and runs exactly what it printed. `devp caches clear pnpm` empties every pnpm store found, and a `cache_max_gb` cap for `pnpm` is measured against all of them together.
- **The engine that is usually bigger than all of them put together**: under the table the report adds one line per container engine installed — Docker, Podman, nerdctl, finch and Apple's `container` — with what it is holding and how much of that it says it could give back. It is there because the mistake this report exists to prevent is clearing 6 GiB of npm cache while a Docker install nobody has looked at in a year sits on 40 GiB. Container disk is **not** in the total above and never will be, because that total answers "what would `devp caches clear all` give back" and `all` never reaches an engine — re-pulling every base image is not something to type by accident. [`devp caches docker`](#devp-caches-docker--devp-caches-podman--devp-caches-containers-engine) is the detailed version, and [`devp caches clear docker`](#devp-caches-clear-engine---dry-run---yes---json) runs the narrow prune commands for you, once you name the engine.
- **What it looks at**:

  | Manager | Cache | Cleared by |
  | :--- | :--- | :--- |
  | `npm` | cache | `npm cache clean --force` |
  | `pnpm` | store | `pnpm store prune` |
  | `yarn` | cache | `yarn cache clean` |
  | `bun` | cache | `bun pm cache rm` |
  | `uv` | cache | `uv cache prune` |
  | `pip` | cache | `pip cache purge` |
  | `conda` | package cache | `conda clean --packages --tarballs --yes` |
  | `cargo` | registry cache, registry sources | deleting `$CARGO_HOME/registry/{cache,src}` — cargo ships no cache subcommand |
  | `go` | module cache, build cache | `go clean -modcache`, `go clean -cache` |
  | `maven` | local repository | **reported only.** `rm -rf ~/.m2/repository` is printed for you to run; dev-prune will not run it — see **The one store dev-prune will not empty** under `clear` below |
  | `gradle` | caches, wrapper distributions | deleting `~/.gradle/caches` and `~/.gradle/wrapper/dists` (`GRADLE_USER_HOME` respected) |
  | `nuget` | global packages | `dotnet nuget locals global-packages --clear` |
  | `vcpkg` | binary cache | deleting the `vcpkg/archives` directory (`VCPKG_DEFAULT_BINARY_CACHE` respected) |
  | `conan` | package cache | `conan remove "*" --confirm` |
  | `ccache` | compiler cache | `ccache --clear` |
  | `sccache` | compiler cache | deleting the sccache directory (`SCCACHE_DIR` respected) — sccache ships no clear subcommand; if the delete is refused, `sccache --stop-server` first, because the daemon holds the directory open |
  | `composer` | cache | `composer clear-cache` |
  | `cocoapods` | cache | `pod cache clean --all` (`CP_CACHE_DIR` respected) |
  | `hex` | package cache | deleting `$HEX_HOME/packages` — Hex ships no clean task |
  | `bundler` | gem cache | deleting `$(gem env gemdir)/cache` — the downloaded `.gem` archives only, never the installed gems beside them |
  | `dart` | pub cache | deleting `hosted/` inside the pub cache (`PUB_CACHE` respected) — `dart pub cache clean` would also take the `git/` checkouts and your globally activated executables |
  | `swift` | swiftpm cache | deleting the shared SwiftPM repository and manifest cache |
  | `terraform` | plugin cache | deleting `TF_PLUGIN_CACHE_DIR` — reported only if you switched the shared cache on; without it every provider is a private copy inside each project's `.terraform/`, which [`devp run`](#5-devp-run-target_path) prunes instead |
  | `poetry` | artifact cache | deleting `artifacts/` inside `poetry config cache-dir` — never `virtualenvs/`, which holds the environments themselves |
  | `pdm` | cache | `pdm cache clear` |
  | `playwright` | browser bundles | deleting the Playwright browsers directory (`PLAYWRIGHT_BROWSERS_PATH` respected) — `npx playwright install` re-downloads only the versions the installed Playwright asks for |
  | `puppeteer` | browser bundles | deleting the Puppeteer cache (`PUPPETEER_CACHE_DIR` respected) — `npx puppeteer browsers install` re-downloads the current one |
  | `huggingface` | hub cache | deleting `hub/` inside the HuggingFace cache (`HF_HOME`, `HF_HUB_CACHE` respected). **Model weights, not packages** — see the warning under `clear` below |
  | `cypress` | binary cache | deleting the Cypress binary cache (`CYPRESS_CACHE_FOLDER` respected) — `npx cypress install` re-downloads the pinned version |
  | `electron` | download cache, builder cache | deleting the `electron` and `electron-builder` caches — prebuilt Electron archives, and electron-builder's store of signing tools and packaged runtimes |
  | `deno` | cache | `deno clean` |

  Each manager is *asked* where its cache is (`npm config get cache`, `pnpm store path`, `go env GOMODCACHE`, `ccache --get-config cache_dir`, `composer config --global cache-dir`, …) rather than assumed, because `CARGO_HOME`, a `--cache-dir` and a corporate `.npmrc` all move it. Every one of those queries is read-only and is run from your home directory, so a project-local `.npmrc` cannot skew a machine-wide answer. A manager that is not installed falls back to the conventional location — a cache left behind by a manager you uninstalled is exactly the multi-gigabyte directory nobody remembers. The JVM, .NET and C++ stores are found by convention plus their relocation variables (`GRADLE_USER_HOME`, `NUGET_PACKAGES`, `VCPKG_DEFAULT_BINARY_CACHE`, `CONAN_HOME`, `SCCACHE_DIR`) rather than by asking — `mvn help:evaluate` boots a JVM and resolves plugins over the network, which is the wrong price for a read-only size report. CocoaPods and Hex are found the same way (`CP_CACHE_DIR`, `HEX_HOME`) for the simpler reason that neither ships a command that prints the path at all. conda is found by convention too — `~/miniconda3/pkgs`, `~/anaconda3/pkgs`, `~/miniforge3/pkgs`, `~/mambaforge/pkgs` and the `~/.conda/pkgs` it falls back to when the installation is not writable — plus `CONDA_PKGS_DIRS` and, for a conda installed somewhere else entirely, the installation root that `CONDA_EXE` names. `conda config --show pkgs_dirs` would answer exactly, and takes seconds to start on a cold shell, which is the same price Maven charges for the same read-only size. Two probes that resolve to the same directory are counted once.

  This is also where most of the .NET and C/C++ story lives: their *dependencies* never live in the repository at all — they live in these machine-wide stores, which is exactly what this command reports. Their in-repository build trees are deletable only through [opt-in adapters](#5-devp-run-target_path). Cargo `target/`, Maven `target/`, Gradle `build/`+`.gradle/`, vcpkg `vcpkg_installed/`, a configured CMake build tree, .NET's `bin/`+`obj/`, the game-engine import caches (Godot's `.godot/`, Unity's `Library/`, Unreal's `DerivedDataCache/`+`Intermediate/`, Defold's `build/`, Cocos Creator's `library/`), Zig's `.zig-cache/`+`zig-out/`, Stack's `.stack-work/`, Cabal's `dist-newstyle/`, sbt's `target/`+`project/target/` and PlatformIO's `.pio/build/` (plus `.pio/libdeps/` when `lib_deps` is declared) are those exceptions: their recoverability claim is rebuild-from-source (`Cargo.lock`/`pom.xml`/`build.gradle`/`vcpkg.json`/`CMakeLists.txt`/the project file beside them, plus the machine-wide stores this command reports), which is why they ship disabled and idle-gate separately through `build_idle_days`. Two of those have to prove which tool made the tree, because their directory names are too generic to trust: cmake_build claims a directory only when it holds a `CMakeCache.txt` naming a source directory inside the same repository, and dotnet_build claims `obj/` only when NuGet's `obj/project.assets.json` records this directory's own project file — `bin/` goes with it only when it holds nothing but `Debug`/`Release` build output — so a `build/` you filled by hand, or a `bin/` holding anything of yours, is left alone. (A repository that knows better can still [declare](#8-devp-config-action) a directory of its own, where the required `rebuild` command is the proof a lockfile could not give.) The `vcpkg` row here is the classic-mode install tree, shared by every project on the machine; the adapter claims only manifest mode's per-project one.
- **Two commands per row, not one**: each cache is printed with `clear: devp caches clear <manager>` above `runs: <the manager's own command>`. They are not synonyms, which is why both are there. What dev-prune clears is added to the lifetime cache total in [`devp stats`](#15-devp-stats---json); the same `npm cache clean --force` typed into a terminal is invisible to it, so the report a week later is short by exactly the space you reclaimed. The manager's command is shown rather than hidden because it is what dev-prune executes, and a tool that will not tell you what it runs is worse than one that repeats itself. Maven is the exception and prints only `clear:` with its own command — dev-prune will not run that one, and says so.
- **Flags**:
  - `--json` — emit one machine-readable document instead of the table. Global within `caches`, so `devp caches clear npm --json` parses the same as `devp caches --json clear npm`.
  - `--volume <VOLUME>` (alias `--drive`) — report only the caches that sit on one drive or filesystem. Takes a drive (`V:`, `V:\`, or the bare letter `V`), a mount point (`/mnt/data`, `/Volumes/Work`), or any path on the one you mean — `--volume .` is the drive you are standing on. Unlike `--json` it is **not** global within `caches`: it narrows the report, there is nothing for it to narrow in `clear`, `docker` or `containers`, and pairing it with one of those is a usage error (exit `2`) rather than a flag that looks accepted and does nothing. A drive that does not parse is also a usage error, because "no caches on that drive" and "that is not a drive" are different answers and only one of them tells you to fix what you typed.
- **Where the total actually is**: on a machine whose projects live on a second disk, "22 GiB of caches" is not the figure that decides anything — the two gigabytes sitting on the drive that is full is. The unfiltered report ends with a `By drive` line breaking the total down per volume, largest first, and `--volume` narrows the whole report to one of them. The narrowing happens **last**, after every verdict: a `cache_max_gb` cap is measured against a manager's whole footprint wherever it is, and a cache no registered repository uses does not become unused just because the repositories that use it are on another drive. Container engines are left out of a filtered report entirely — an engine reports its own disk from inside a VM image with no path on this filesystem, so it belongs to no drive; `devp caches docker` has that number. The clear commands are not drive-specific either: they empty that manager's cache wherever it is, which for every manager but `pnpm` is one place.
- **Examples**:
  ```bash
  devp caches
  devp caches --json | jq '.summary.total_bytes'
  devp caches --volume V:          # only what sits on the V: drive
  devp caches --drive /mnt/data    # the same flag, spelled the other way
  devp caches --volume . --json | jq '.summary.total_bytes'
  ```

#### `devp caches clear <MANAGER> [--over-cap] [--unused] [--dry-run] [--yes] [--json]`

<!-- Heading kept as-is on purpose: published CHANGELOG entries link to its anchor. -->

Also takes `--except <MANAGERS>` with `all`, and a comma-separated list as the target — both described below.

- **Description**: Empties one manager's cache, or every one of them. What is about to go is listed and sized first, and unless `--yes` answers for you, it asks.
- **Why this is not a contradiction of the above**: the report still deletes nothing, and nothing that runs on its own empties a cache except the opt-in size limit above (off by default, two caches only). No Git hook clears a cache. `clear` otherwise runs only when you type it. It exists because typing the command the report already prints is the whole of what it does, and doing it by hand for every manager on the machine is tedious.
- **`<MANAGER>`**: a manager name as the report prints it — `npm`, `pnpm`, `yarn`, `bun`, `uv`, `pip`, `conda`, `cargo`, `go`, `gradle`, `nuget`, `vcpkg`, `conan`, `ccache`, `sccache`, `composer`, `cocoapods`, `hex`, `bundler`, `dart`, `swift`, `terraform`, `poetry`, `pdm`, `playwright`, `puppeteer`, `huggingface`, `cypress`, `electron`, `deno` — or `all` for every one found. Every container engine name is accepted here too and handled by [the entry below](#devp-caches-clear-engine---dry-run---yes---json), because `devp caches clear docker` is where a person looks for it; `--over-cap` and `--unused` with an engine name are a **usage error** (exit `2`) rather than a silently ignored flag. A manager that has more than one cache (cargo, go, gradle, electron) clears both. An unrecognised name is a **usage error** (exit `2`) that lists the ones it knows. `maven` is recognised and refused, with the reason and the command — see the next entry but one. The target also takes a comma-separated list — `devp caches clear npm,uv,pip` empties exactly those three, a one-time whitelist. `all` inside a list, an engine inside a list, and `maven` inside a list are each a **usage error** (exit `2`): the first decides nothing, an engine's consent is naming it alone, and writing `maven` down is not quieter consent than naming it alone.
- **How each one is emptied**: through the manager's own subcommand wherever one exists (`npm cache clean --force`, `pnpm store prune`, `go clean -modcache`), because the manager knows what is still referenced and keeps its own bookkeeping consistent — `pnpm store prune` and `uv cache prune` deliberately keep part of the store, which no directory delete can work out. The rest are cleared by removing a directory, and the path removed is the one this command already resolved and sized — never a string handed to a shell. Some of those ship nothing equivalent at all (`cargo`, `gradle`, `vcpkg`, `hex`, `swift`, and the browser and model caches, which are directories no tool owns a clean command for). The others ship one that does *more* than clear a cache, and dev-prune deliberately does less: `dart pub cache clean` would take your globally activated executables and your `git/` checkouts along with the downloaded packages, `gem cleanup` uninstalls gems rather than emptying the archive cache, and Poetry's cache directory holds `virtualenvs/` beside `artifacts/`. In each of those the row names the one subdirectory that is a download cache, and nothing above it. conda's own subcommand carries a caveat it is worth repeating: `conda clean --packages` keeps whatever its environments reference through a hardlink, and conda documents that it does not check for packages an environment linked by *symlink* instead. An environment broken that way is reinstallable from the channel it came from, which is why this is a note on the row rather than a refusal like Maven's, but it is the reason the row says so.
- **The one store dev-prune will not empty**: `~/.m2/repository` is Maven's *local repository*, not a download cache. `mvn install` writes there, and so does `mvn install:install-file` — the documented way to use a jar that is in no repository at all, which is how a driver behind a click-through licence or a partner SDK ends up on a machine. Those artifacts, and `-SNAPSHOT` builds of your own modules, exist nowhere else; there is no remote to fetch them back from. Maven does record each artifact's origin in a `_remote.repositories` file, but documents that file as internal and free to change without notice, and writes it only from Maven 3 onward — betting the unrecoverable half of the tree on that is not a bet this tool makes. So `devp caches` sizes the repository and prints the command, `devp caches clear maven` is a **usage error** (exit `2`) that explains why and repeats the command, and `devp caches clear all` skips it with the same note and clears everything else.
- **If the manager is not installed**: the row is reported as failed rather than worked around. dev-prune will not delete a store directly when the manager that owns it is the only thing that knows what is safe to keep.
- **What it costs**: nothing is lost — every manager re-downloads what it needs. What goes is time, in every project on the machine, on the next install and the next [`devp restore`](#9-devp-restore-path---last-run).
- **The one row where "re-downloads it" is not a promise**: `huggingface` is model weights, not packages. A registry hands a published version back forever; a model hub does not. A gated or now-private repository will refuse the file to the same token that fetched it last month, and a checkpoint from a revision that has since been deleted is simply gone. The re-download is also measured in tens of gigabytes rather than tens of megabytes. It is still cleared like any other row, because a cache full of models you evaluated once is exactly the directory this command exists for — but it is the one worth looking inside first, and `--dry-run` prints the path to look at.
- **Freed size is measured, not assumed**: each cache is sized again after the clear and the report shows `before - after`, so a `prune` that kept half the store says so, and a half-failed clear reports what actually went.
- **A clear that fails after freeing something says so**: the row reads `partly cleared`, not `not cleared`, with the manager's own message beside it (`exit code 1`, or `ended without an exit code` when it was killed), and the closing line is a warning (`Freed 1.2 GiB, but 1 cache did not clear completely.`) rather than a green `Freed` line. The exit code is `1` in both cases. In `--json` the row carries `"partial": true`.
- **Flags**:
  - `--except <MANAGERS>` — with `all`: leave these managers out, comma-separated — `devp caches clear all --except npm,uv` is the one-time blacklist, the mirror of naming a list. With a named target it is a **usage error** (exit `2`) — a list already says exactly what to clear, so the honest spelling is dropping the name from the list. An unknown or engine name in the list is a **usage error** too (`all` never reaches an engine, so there is nothing to except).
  - `--over-cap` — narrow the selection to managers that have outgrown their `cache_max_gb` entry. `devp caches clear --over-cap all` is the whole point of the setting: it empties every cache that has grown past the ceiling you chose and leaves the rest alone. With no caps set it clears nothing and says so.
  - `--unused` — narrow the selection to managers that no registered repository uses. This is the safest thing this command does: a cache with nothing behind it holds packages downloaded for projects that are no longer on this disk, so emptying it costs nothing to re-download for anything you still have. Combine it with `--over-cap` to take only the caches that are both unused *and* oversized. It refuses with exit `2` when there are no registered repositories on disk to check against, because every cache would otherwise look unused.
  - `--dry-run` — list and size what would go; touch nothing. (Global flag.)
  - `--yes` / `-y` — skip the confirmation. (Global flag.) Without a terminal on stdin the prompt is not shown at all: dev-prune says to pass `--yes` and clears nothing.
  - `--json` — emit one machine-readable document. **Requires `--yes` or `--dry-run`**, because a prompt on a pipe is a hang and the fallback notice would land inside the document.
- **Exit codes**: `0` if every named cache was cleared, `1` if any could not be (the rows print either way, and the reason goes to stderr), `2` for an unknown manager name (in the target or in `--except`), for `maven` anywhere in the target, for `--except` with a named target, or for `--json` without `--yes`.
- **Examples**:
  ```bash
  devp caches clear npm            # one manager, after confirming
  devp caches clear cargo          # both cargo rows: registry cache and sources
  devp caches clear npm,uv,pip     # just these three — a one-time whitelist
  devp caches clear all --except npm,uv  # everything but these — a one-time blacklist
  devp caches clear all --dry-run  # everything that would go, nothing touched
  devp caches clear all --yes      # no prompt, for a script
  devp caches clear go --json --yes
  devp caches clear all --over-cap  # only the ones past their cache_max_gb
  devp caches clear all --unused    # only the ones no registered repository uses
  ```

#### `devp caches docker` / `devp caches podman` / `devp caches containers [ENGINE]`

- **Description**: What a container engine is holding — images, containers, local volumes and build cache — each with a count, a size and how much of that size the engine believes it could give back. Then the commands that would give it back, narrowest first. `docker` and `podman` are shorthands for `containers docker` and `containers podman`; with no engine named, `containers` reports every one it finds and lists any local Kubernetes clusters.
- **This report deletes nothing**, with or without `--yes`, and no scheduler or Git hook reaches container disk at all — that part is permanent. What the report does is print the commands, and from 1.17.0 [`devp caches clear <engine>`](#devp-caches-clear-engine---dry-run---yes---json) runs the narrow ones for you rather than leaving you to retype them in another window. Volumes stay yours: an image's registry tag can be retagged or deleted out from under you and the Dockerfile that built it may not be on this disk, but both can be fetched or rebuilt for the price of time — what is inside a named volume exists nowhere else, at any price.
- **Why it asks the engine instead of measuring the disk**: on Docker Desktop and Podman the store lives inside a VM disk image the host filesystem cannot see, and `~/.docker` is configuration rather than data — a size taken off the filesystem would be wrong by orders of magnitude, in the reassuring direction. Asking `system df` is also the only way to learn what is *reclaimable*, which is the figure that decides anything: 40 GB of images with 38 GB dangling is a different situation from 40 GB with 2 GB dangling.
- **An engine that is installed and not running** is reported as exactly that, quoting the engine's own first line, and contributes no figures. "Cannot connect to the daemon" and "permission denied on the socket" are different problems with different fixes, and a tidied-up dev-prune sentence in place of the engine's own would hide which one it is. A blank is not a zero: `--json` omits the size keys entirely rather than sending `0`.
- **An engine that is not installed** is absent from the report rather than listed as missing. `devp caches docker` on a machine without Docker says so and exits `0`.
- **Kubernetes is named and deliberately not sized**: kind, k3d and minikube run their nodes as containers, or as a VM disk belonging to an engine already in the table, so their disk is counted there — a figure beside the cluster name would be the same gigabytes twice. The list is read out of your kubeconfig with `kubectl config get-contexts`, which contacts nothing, and a context whose name is not one of the known local ones is filtered out rather than dialled. Delete a cluster with its own tool (`kind delete cluster`, `minikube delete`, `k3d cluster delete`), which is what actually releases the space.
- **`[ENGINE]`**: `docker`, `podman`, `nerdctl`, `finch` or `container` (Apple's, on Apple silicon). An unrecognised name is a **usage error** (exit `2`) that lists every engine dev-prune knows, generated from the same table the report itself is driven by — so a name in that message is a name that works.
- **Flags**:
  - `--json` — emit one machine-readable document instead of the report. It carries no prune command anywhere, on purpose: no field in the contract should be one command substitution away from `docker system prune --volumes`.
- **Exit codes**: `0` whether an engine answered, was stopped, or was not installed — none of those is a dev-prune failure. `2` for an engine name it does not know.
- **Examples**:
  ```bash
  devp caches docker               # images, containers, volumes, build cache
  devp caches podman               # the same, for Podman
  devp caches containers           # every engine installed, plus local clusters
  devp caches containers nerdctl   # just that one
  devp caches containers container # Apple's engine, on Apple silicon
  devp caches docker --json | jq '.summary.reclaimable_bytes'
  ```

#### `devp caches clear <ENGINE> [--dry-run] [--yes] [--json]`

- **Description**: Runs the narrow prune commands the report above prints — build cache, unused images, stopped containers — and counts what they gave back. `<ENGINE>` is `docker`, `podman`, `nerdctl`, `finch` or `container`.
- **What it runs**, printed before it runs anything, and never anything else:

  | Engine | Commands |
  |---|---|
  | docker | `docker builder prune -a -f`, `docker image prune -a -f`, `docker container prune -f` |
  | podman | `podman builder prune -a -f`, `podman image prune -a -f`, `podman container prune -f` |
  | nerdctl | `nerdctl system prune -a -f` |
  | finch | `finch system prune -a -f` |
  | container | `container image prune -a`, `container prune` |

  nerdctl gets one command rather than three because its narrow subcommands are spelled differently across versions and `system prune` is the spelling that has been stable. finch is nerdctl inside a Lima VM and forwards `system` to it verbatim, so it gets the same one.

  Apple's `container` is the odd one twice over. It has no `system prune`, so images and containers are two steps; and its prune subcommands neither ask a question nor define a `-f`, so unlike every row above them these run the moment they are typed. dev-prune still prints the plan and still asks — the confirmation is dev-prune's, not the engine's — and the report says so in as many words before the list. There is no build-cache step because BuildKit lives in a separate builder VM, and `container builder delete` removes that VM rather than pruning what it cached, which is more than clearing a cache.
- **Volumes are not in that table, and no flag puts one in it.** There is no argument anywhere in it containing the word "volume", and a unit test fails the build if one appears. This is not the same promise as the rest of the tool: an image can be pulled again and a build cache rebuilt, so those are a question of consent, and consent is what the prompt is for. A named volume holds the only copy of what is in it, so a volume goes only when someone names it. `--include-volumes` is how you name it: after the steps above run, dev-prune lists the engine's unused volumes by name and you type the numbers of the ones to delete, one unforced `<engine> volume rm <name>` each. dev-prune never runs `<engine> volume prune`, with or without the flag.
- **Why dev-prune runs it at all**: because the alternative was worse. The report used to end by printing four commands and asking you to go and run one, which made the space it reclaimed yours to have remembered — and left dev-prune unable to count it, so 20 GiB of build cache you cleared on its advice never appeared in `devp stats`.
- **Nothing schedulable reaches this.** No daemon, no Git hook and no `devp run` path calls it, with or without `--yes`. The rule the unattended pass follows — delete only what a lockfile rebuilds — is unchanged; this is the foreground kind, asked for by name, with what is about to happen printed first.
- **The estimate excludes volumes**: the engine's own reclaimable figure counts unused volumes, and none of the commands above touches one. Printing it whole would promise back space these steps cannot give, so the volume row comes out of the headline number and is named separately as left alone. To pick which of those volumes go, by name and one at a time, add `--include-volumes`; without it the row is not touched.
- **Freed size is the engine's answer, not the sum of the steps**: `system df` before, `system df` after, and the difference. Container layers are shared, so three `image prune` lines can each report a gigabyte while the disk gives back one — adding what the commands claim produces a number that cannot be true.
- **What it costs**: a pull of the whole layer stack next time, and a cold build cache. That is why `devp stats` counts it on its own line rather than adding it to the other two.
- **An engine that is not installed**, or is installed with its daemon stopped, is a **usage error** (exit `2`) quoting the engine's own words — dev-prune does not start deleting on a guess about why something did not answer.
- **Flags**:
  - `--dry-run` — print the commands and the estimate; run nothing. (Global flag.)
  - `--yes` / `-y` — skip the confirmation. (Global flag.)
  - `--json` — emit one machine-readable document. **Requires `--yes` or `--dry-run`**, for the same reason as the manager form.
  - `--include-volumes`: after the steps above run, list the engine's unused volumes by name and ask which of them to delete. The answer is row numbers, ranges like `1 3-5`, `all`, or Enter for none; each pick runs one `<engine> volume rm <name>`, never forced, and an answer that does not read as numbers from the list deletes nothing. docker and podman only: the other engines cannot list only their unused volumes, so the flag is a usage error there, naming `<engine> volume ls` as yours to run. It refuses `--yes`, `--json` and a piped stdin, all usage errors: the picking is the point, so only a person at a terminal can answer it, and nothing scheduled or scripted can reach it. `--dry-run` is the one unattended spelling and deletes nothing: it lists the unused volumes by name and size and prints the `devp caches clear <engine> --include-volumes` line to paste, so a script or an agent can prepare the hand-off and a person runs the final command. The command it prints is devp's own rather than a raw `volume rm`, because a pick made through devp is measured and counted on `devp stats` and a raw engine command is not. The pick list also arms only within ten minutes of a completed dry run for that engine: typed cold, the real command runs the dry run instead, says so at the top, and the same line typed again within ten minutes reaches the picking. Both spellings of the dry run start the window, so there is never a third step.
- **Exit codes**: `0` if every step finished, `1` if any did not (the rows print either way), `2` for `--json` without `--yes`, for `--over-cap` or `--unused`, for `--include-volumes` alongside `--yes`, `--json` or a piped stdin, for `--include-volumes` on an engine that cannot list its unused volumes, or for an engine that did not answer.
- **Examples**:
  ```bash
  devp caches clear docker --dry-run   # the three commands and the estimate
  devp caches clear docker             # after confirming
  devp caches clear podman --yes
  devp caches clear docker --include-volumes   # then pick unused volumes by name
  devp caches clear docker --include-volumes --dry-run   # list the volumes, print the line to paste, delete nothing
  devp caches clear docker --json --yes | jq '.summary.freed_bytes'
  ```

---

### 8. `devp config [ACTION]`
- **Description**: Manage global settings, per-repository configuration (`.devprune.json`), background daemons, Git hooks, or the OS file manager's icon for `.devprune.json`.
- **Sub-Actions**:
  - `config get <key>`: View a global setting.

    **The language this is all in** — What dev-prune prints its own headings and summary lines in.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `language` | `en` | Which catalogue dev-prune draws its own headings and summary lines from: `en`, `zh`, `hi`, `te`, `ta`, `kn`, `ml`, `bn`, `mr`, `gu`, `pa` or `sa`. Everything a script reads stays English in every one of them — `--json`, exit codes, flag names, config keys and adapter names — so translating the interface can never change what a pipeline sees. A key a catalogue has not translated falls back to English rather than printing blank. `DEV_PRUNE_LANG=te devp run` overrides the setting for one command; the OS locale is deliberately never consulted. English is the only catalogue a native speaker has reviewed, and `devp config set language` says so when the one you picked has not been — see [TRANSLATIONS.md](TRANSLATIONS.md) |
    | `recommendations` | `true` | Whether `devp run --dry-run` ends with the `Detected, but switched off` section naming the opt-in adapters that would have found something, and whether the `--json` document carries the matching `recommendations` key. Changes nothing about what is scanned or deleted; turn it off once you have made your adapter choices and the reminder has become noise. It also silences the large-cache suggestion and the one-time GitHub star line |

    **What gets pruned** — The size and age of what a pass will consider at all.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `idle_days` | `15` | How long a repository must be untouched before it is a prune candidate |
    | `min_size_mb` | `0` | Smallest bloat directory worth deleting, in MiB; `0` disables the floor |
    | `scan_depth` | `6` | How many directory levels below a repository root discovery descends. Accepts `1`–`32`; every extra level costs walk time |
    | `disabled_adapters` | *(none)* | Adapters to leave alone entirely, by name, comma-separated. A disabled adapter is not detected, not counted by `stats`, not probed for by `doctor` and never pruned — as if the ecosystem were not installed. `devp config set disabled_adapters -` clears the list |
    | `adapter_idle_days` | *(none)* | Per-adapter idle windows, as `cargo=90,npm=30`. Each raises only its own adapter's wait — `max(idle_days, build_idle_days, this)` — and can never lower one. `devp config set adapter_idle_days -` clears the map |
    | `auto_follow_drives` | `true` | Whether a drive that returns at another place (a new Windows letter, a new Linux or macOS mount point) is recognised by its volume identity and its inactive entries re-pointed with their history. Off, they stay inactive and nothing is re-pointed. The safety side does not change: a path that now belongs to a different volume is inactive either way, and every repository on a recorded drive is checked again just before it is pruned or restored ([how](BACKGROUND_AUTOMATION.md#checked-again-before-each-repository)) |

    **Before anything is deleted** — The checks that stand between a candidate and a deletion.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `require_confirmation` | `true` | Whether a prune pass asks before deleting |
    | `allow_manifest_rewrite` | `false` | Whether verification may *repair* a lockfile that has drifted from its manifest, instead of refusing. Off, every adapter verifies read-only; on, each runs its writing form (`npm install --package-lock-only`, `uv lock`, `cargo generate-lockfile`, `go mod tidy`, …). If the writing form fails and a lockfile was already there, the read-only check still runs and the prune proceeds if it passes, so turning this on never prunes less than leaving it off (npm 12 can refuse the writing form with `EALLOWREMOTE` on a lockfile `npm ci --dry-run` accepts) |
    | `command_timeout_secs` | `600` | Ceiling on any one package-manager command dev-prune runs — the lockfile check before a delete, and the reinstall `devp restore` performs. Nothing is compiled under it: the opt-in build adapters run no command at all during a prune. The one exception is a restore whose install builds a native module. The limit is per command, not per run, and scans have no overall limit: only a single `git` call that stops answering is cut off, after 120 seconds, and that repository is skipped for the pass |

    **Build trees — off by default** — Everything here comes back by recompiling rather than downloading, which is minutes rather than seconds. That is the whole reason each one is a switch.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `enable_cargo` | `false` | Turn on the opt-in Cargo adapter (`target/` — compiler output, so it comes back by recompiling rather than downloading) |
    | `enable_gradle` | `false` | Turn on the opt-in Gradle adapter (`build/`, `.gradle/` — they come back by recompiling) |
    | `enable_maven` | `false` | Turn on the opt-in Maven adapter (`target/`) |
    | `enable_swift` | `false` | Turn on the opt-in Swift Package Manager adapter (`.build/` — compiled modules, so they come back by recompiling) |
    | `enable_dart` | `false` | Turn on the opt-in Dart/Flutter adapter (`.dart_tool/` — pub metadata restores in a second, but the `build_runner` and `flutter_build` caches beside it come back by recompiling) |
    | `enable_mix_build` | `false` | Turn on the opt-in **Elixir** Mix build-tree adapter (`_build/` — Mix is Elixir's build tool, and this is where it puts the compiled project and every compiled dependency. Separate from the always-on `mix` adapter, which claims only the downloaded `deps/` beside it: that comes back by downloading, this one only by recompiling) |
    | `enable_vcpkg` | `false` | Turn on the opt-in vcpkg adapter (`vcpkg_installed/` — manifest mode's per-project install tree, holding ports vcpkg compiled from source; `vcpkg install` builds them again) |
    | `enable_cmake_build` | `false` | Turn on the opt-in CMake adapter (any tree holding a `CMakeCache.txt` that records a source directory inside this repository — the next `cmake --build` compiles it again; a `build/` you made by hand has no cache file and is never claimed) |
    | `enable_dotnet_build` | `false` | Turn on the opt-in .NET adapter (`bin/` and `obj/` MSBuild wrote — `obj/project.assets.json` must record this directory's own project file, and `bin/` is claimed only when it holds nothing but `Debug`/`Release` build output; the next `dotnet build` writes both again) |
    | `enable_godot` | `false` | Turn on the opt-in Godot adapter (`.godot/`, and `.import/` on Godot 3, hold the editor's imported-resource cache; the editor re-imports every asset the next time it opens the project) |
    | `enable_unity` | `false` | Turn on the opt-in Unity adapter (`Library/` and `Temp/` beside a `ProjectSettings/ProjectVersion.txt` carrying an `m_EditorVersion:` line; refused while `Temp/UnityLockfile` says the editor is open; the editor re-imports on next open) |
    | `enable_unreal` | `false` | Turn on the opt-in Unreal adapter (`DerivedDataCache/` and `Intermediate/` beside a `.uproject` with a `"FileVersion"` key; `Saved/`, `Binaries/` and `Content/` are never claimed; the editor rebuilds the DDC on next open) |
    | `enable_defold` | `false` | Turn on the opt-in Defold adapter (`build/` beside a `game.project` carrying a `[project]` section; the next build regenerates it; `.internal/` and `assets/` are never claimed) |
    | `enable_cocos` | `false` | Turn on the opt-in Cocos Creator adapter (`library/` and `temp/`, claimed only when `package.json` names Cocos Creator; the exported `build/` output is never claimed; the editor re-imports on next open) |
    | `enable_zig` | `false` | Turn on the opt-in Zig adapter (`.zig-cache/`, `zig-cache/` and `zig-out/` beside a `build.zig` declaring a `pub fn build`; `zig-out/` is the build system's own install prefix, so the next `zig build` writes all three again) |
    | `enable_stack` | `false` | Turn on the opt-in Haskell Stack adapter (`.stack-work/` beside a `stack.yaml` that names its `resolver:` or `snapshot:`; the next `stack build` compiles it again) |
    | `enable_cabal` | `false` | Turn on the opt-in Haskell Cabal adapter (`dist-newstyle/` beside a `cabal.project` declaring its `packages`; a lone `*.cabal` file is never claimed; the next `cabal build` compiles it again) |
    | `enable_sbt` | `false` | Turn on the opt-in sbt adapter (`target/` and `project/target/` beside a `build.sbt` carrying a setting, or whose `project/build.properties` pins `sbt.version`; the next `sbt compile` writes both again) |
    | `enable_nx_turbo` | `false` | Turn on the opt-in Nx and Turborepo adapter (`.nx/cache`, `.nx/workspace-data` beside a git-tracked `nx.json`, and `.turbo/cache` beside a git-tracked `turbo.json` or `turbo.jsonc`, with a JavaScript lockfile beside the config file; refused when anything under them is tracked; everything else under `.nx/` and `.turbo/` is left alone; the next `nx <target>` or `turbo run <task>` recomputes whatever the cache used to answer) |
    | `enable_platformio` | `false` | Turn on the opt-in PlatformIO adapter (`.pio/build/` beside a Git-tracked `platformio.ini`, plus `.pio/libdeps/` when it declares `lib_deps`; never `.pio/` as a whole; the next `pio run` writes them again) |
    | `build_idle_days` | `45` | Extra idle threshold for the opt-in build adapters (cargo, gradle, maven, swift, dart, mix_build, vcpkg, cmake_build, dotnet_build, godot, unity, unreal, defold, cocos, zig, stack, cabal, sbt, nx_turbo, platformio), applied as `max(build_idle_days, idle_days)` |

    **Shared download caches** — The cap only ever marks: clearing is a command you type, unless you turn on `cache_auto_trim`.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `cache_max_gb` | *(none)* | Per-manager cache size caps in GiB, as `default=10,npm=4`. Keyed by the names [`devp caches clear`](#devp-caches-clear-manager---over-cap---unused---dry-run---yes---json) takes, not by adapter name, plus `default` for every manager not named separately — suggested as `default=10` on the first run. A capped manager over its ceiling is marked in `devp caches`; nothing is ever deleted by the cap itself. `devp config set cache_max_gb -` clears the map |
    | `cache_auto_trim` | `false` | When true, the scheduled pass (and a confirmed `devp run`) empties the Go build cache or the ccache cache if it is over `cache_limit_gib`. No other cache is ever touched. Offered in the setup wizard as a plain yes or no, defaulting to no |
    | `cache_limit_gib` | `20` | The size, in whole GiB (at least 1), above which one allow-listed cache is trimmed when `cache_auto_trim` is on. Per cache, not a total. `devp caches` marks any cache over it either way |

    **Running without being asked** — What dev-prune may install on this machine, and how often it may act on its own.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `auto_setup` | `true` | Whether the integration pass may run unattended at all. On a machine that has never accepted the first-run walkthrough the pass also waits for that yes — the setting says it *may* run, the walkthrough is what says it may start ([Background Automation](BACKGROUND_AUTOMATION.md#the-first-run-asks-first)) |
    | `auto_config` | `false` | Whether `devp init` / `devp link` write a default `.devprune.json` into newly registered repositories |
    | `auto_daemon` | `true` | Whether that pass may register the OS scheduler |
    | `auto_discover` | `true` | Whether the scheduled background pass looks for unregistered repositories by itself, using the same sources as [`devp init --auto`](#1-devp-init-paths). Registering is not pruning — a discovered repository is still only touched once it is idle and a lockfile proves the directory rebuildable — and a repository holding an `ignore.devprune.json` is never registered. Which arrivals reach the hooks and which only discovery can catch: [How a repository gets registered](BACKGROUND_AUTOMATION.md#how-a-repository-gets-registered) |
    | `check_interval_days` | `2` | How often the OS scheduler runs a pass. Saving a new value updates the registered schedule as well, and says so; if the scheduler refuses, it says that instead and names `devp daemon install` |
    | `auto_hooks` | `true` | Whether that pass may install the global Git hooks |
    | `auto_hooks_chain` | `false` | Whether it may take a `core.hooksPath` another tool holds, forwarding every hook on to it. Off by default because that setting is one slot, global to the machine, and already somebody else's: taking it rewires husky, pre-commit or lefthook for every repository you have |

    **Keeping dev-prune current** — Whether this copy looks for a newer one, and whether it may install it.

    | Key | Default | Meaning |
    | :--- | :---: | :--- |
    | `update_check` | `true` | Whether the periodic release check runs (see [`devp update`](#10-devp-update---offline----install----channels)) |
    | `update_check_interval_days` | `7` | Minimum gap between two release checks |
    | `update_check_timeout_secs` | `5` | How long that one request may hang before it is abandoned |
    | `auto_update` | `true` | Download and install a newer release by itself at the end of a prune pass, once the release check has found one. Never runs a package manager unattended, and stands aside entirely on WinGet, Scoop and Homebrew, where the manager owns the upgrade |
    | `version_lock` | `false` | Pin this copy to the version it is. While it is on, nothing dev-prune does replaces the binary: `auto_update` does not run however it is set, `devp update --install` and `devp install --channel` refuse, and the install scripts leave it alone. There is no flag that bypasses it — `devp config set version_lock false` is the only way back |


    Three of these have a per-repository form in that repository's `.devprune.json` or
    `project.devprune.json`, where they win for that tree only: `idle_days` (spelled
    `override_idle_days` there), `min_size_mb` and `scan_depth` — the three whose right
    value genuinely depends on the project rather than on you. The rest are deliberately
    global. A repository config can arrive in a clone somebody else wrote, so a
    per-repository `allow_manifest_rewrite` would let a repository you have never read
    grant itself permission to have its own tracked manifests rewritten during an
    unattended pass; `auto_*` and `update_check*` describe your machine, not a project,
    and would mean nothing per repository.

    A value outside the accepted range is rejected with the range in the message, not
    silently clamped. `scan_depth` included: `config set` refuses `0` and anything above
    `32` outright. The clamp to that range still exists, but only as the backstop for a
    hand-edited config file — a value typed at the CLI gets the truth, not a silent
    substitution.

  - `config set <key> <value>`: Modify global setting value.
  - `config show [--update]`: View all configuration values or force global update.

    It ends with whatever the first run recommends and this machine has not taken yet,
    in two tiers. **Recommended** is the twenty adapters and build trees that are off by
    default because they are not universally wanted, not because they are risky —
    `enable_cargo`, `enable_gradle`, `enable_maven`, `enable_swift`, `enable_dart`,
    `enable_mix_build`, `enable_vcpkg`, `enable_cmake_build`,
    `enable_dotnet_build`, `enable_godot`, `enable_unity`, `enable_unreal`,
    `enable_defold`, `enable_cocos`, `enable_zig`, `enable_stack`, `enable_cabal`,
    `enable_sbt`, `enable_nx_turbo`, `enable_platformio` — plus `cache_max_gb`,
    suggested as `default=10`. **Recommended, with one thing to know first** is
    `allow_manifest_rewrite` alone, printed with the reason it is in a tier of its own.
    Nothing outstanding prints nothing.

    `cache_max_gb` is the one suggestion that is not a yes-or-no. Any ceiling counts as
    having taken it: a machine with `npm=4` set by hand reads as done, is never listed
    as outstanding, and is never overwritten by `config recommended`.
  - `config recommended [--with-cautious] [--detected]`: Turn on everything in the first tier, in one
    command. It reads the same table the configurator reads, so the shortcut and the
    walkthrough can never disagree about what "recommended" means. A setting already
    satisfied is listed under **Already set** and left exactly as it is — for
    `cache_max_gb`, that means any ceiling you chose yourself survives.

    `--detected` switches on only the build tools that a registered repository uses,
    judged by the same detection `devp run --dry-run` reports. The rest are listed under
    **Left off: no registered repository needs these**, each with the `devp config set`
    command that turns it on. With no repositories registered there is nothing to detect,
    and it says so.

    `--detected` also checks the machine. A build tool whose repositories exist but whose
    tooling is not on `PATH` (Gradle without `gradle` or `java`, `uv` without `uv` and a
    Python, and so on, one row per adapter in `src/adapters/tooling.rs`) is left off and
    listed under **Left off: the tool is not installed here**, with one line naming what
    is missing and the install command for your system (`winget`, `brew` or `apt`, or the
    official link where there is no package). It is information only: nothing is run for
    you, a switch you turned on yourself stays on, and `devp doctor` and the first-run
    screen print the same line. Python is looked for as `python` or `python3`, `PATHEXT`
    is honoured on Windows, and the Microsoft Store placeholder in `WindowsApps` does not
    count as Python unless a Store Python package is installed beside it. In
    `devp run --dry-run --json` each entry under `recommendations` carries
    `tools_missing` (an array, empty when nothing is missing) and `install_hint`
    (a string, or `null`).

    Accepting a recommendation never overwrites what you set. A map or list setting
    (`cache_max_gb`) keeps every entry you have and gains only the recommended ones you
    lack. A yes-or-no or a number is replaced only while it still holds its default; one
    you changed is listed under **Kept yours** with the advised value beside it, and the
    configurator marks the row "kept yours". A value you set back to the default by hand
    cannot be told from one you never touched, so it is replaced.

    `--with-cautious` adds the second tier. Without it, `allow_manifest_rewrite` is
    named, explained and left alone — a command nobody passed a flag to is not the
    thing that starts editing files Git tracks.

    It never marks the settings as reviewed. This is a shortcut past the decision, not
    the screen that puts the decision in front of somebody, so a machine configured this
    way still gets the walkthrough it is owed. Put any of it back with
    `devp config set <key> false`.
  - `config wizard [--no-tui]`: Open the configurator — a full-screen view of
    every setting, with the [`devp trust`](#18-devp-trust---json---fix-ownership) declaration in front of
    it so what the tool is allowed to do is on screen before any of it is configurable.
    `Enter` is the "keep going" key. On a row with an untaken recommendation it takes
    that advice and moves on; on any other row it just moves on; on the **Finish** line
    it opens a summary listing exactly what will be written, and one more `Enter`
    writes it. So pressing nothing but `Enter` reviews every setting, accepts the
    recommendations along the way, and finishes — the whole first-run walkthrough is
    one key, held down. The walk starts at the top of the list and visits every row,
    so what it configures is the whole thing rather than whatever happened to be below
    the cursor. Since 1.17.0 that includes the cautious tier
    (`allow_manifest_rewrite`): it is recommended on, so the walk takes it with the
    rest — it still starts switched off, and `Space` on its row still declines it.
    `a` is the impatient version — it takes every remaining recommendation at once
    and jumps straight to the summary, applying exactly what holding `Enter` would have
    applied. `Shift`+`Enter` does the same
    thing where your terminal reports the modifier; `a` is the spelling that works
    everywhere, which is why it is the one in the footer. Arrow keys move without
    accepting anything, `Space` changes the highlighted setting
    (a toggle flips, a number opens a field, `disabled_adapters` opens the adapter
    checklist), `r` puts one back, and `q` leaves without saving, from any screen.
    Nothing is written until the summary says so.

    The line-by-line form (`--no-tui`) has its own version of the gesture: two empty
    lines keep the defaults, and, if you changed anything, a list of every change and a
    second two-empty-line confirmation before any of it is written. Two rather than
    one, because in line mode a single `Enter` is what people press to dismiss a prompt
    they have stopped reading — the full-screen view does not need the doubling,
    because its `Enter` walk always lands on the summary before anything is saved.

    It runs itself twice: once on a fresh install — where it opens *before* the
    integration pass and doubles as the first-run consent: the declaration screen ends
    with exactly what finishing the walkthrough installs, finishing it runs the pass
    honouring whatever you switched off on the way, and quitting (`q`) installs
    nothing, durably — and again after an upgrade that added a setting you
    have never been shown — that one is marked `NEW`. The cursor still starts at the
    top, because the walk only moves downwards and opening halfway down the list meant
    holding `Enter` never offered the rows above. Settings you already confirmed are
    never re-asked.

    It never runs unattended: no TTY means it is skipped, not guessed at. `--no-tui`, and
    the `DEV_PRUNE_NO_TUI` environment variable, ask one question per line instead —
    for terminals the full-screen view cannot drive, and for agents, which hold a real
    terminal and will never press a key. An agent configuring dev-prune should use
    `devp config set <key> <value>`, which needs no interaction at all.
  - `config project [PATH] [--update] [--team]`: Inspect or create per-repository
    config.

    Without `--team` this is `.devprune.json`, the personal half. Whenever the CLI
    writes it, it also records `.devprune.json` and `ignore.devprune.json` in the
    repository's `.git/info/exclude`, so the config — one machine's preference, not part
    of the project — never shows up in `git status` and the shared, tracked `.gitignore`
    is never modified.

    `--team` addresses `project.devprune.json`, the half meant to be committed. Same
    keys, same schema, and deliberately *not* excluded — being visible to git is the
    entire reason it exists. Use it for decisions that belong to the project rather than
    to your machine: "this repository is never pruned", "the build here takes long enough
    that 45 days is too eager", "do not scan below three levels".

    | | `project.devprune.json` | `.devprune.json` |
    |---|---|---|
    | In `git status` | yes — commit it | no, `.git/info/exclude` hides it |
    | Decides | every key it names | every key the project file does not name |
    | Written by dev-prune | never | `--update`, the workspace toggles, `[i]` in the dashboard |
    | Repaired by `devp doctor --fix` | no — reported, then left to `git checkout` | yes, renamed aside |

    **Precedence is project-then-personal, which is the inverse of the usual
    local-overrides-shared convention, and deliberate.** These settings are ones a
    *project* decides; a team that has written down "this repository is not worth
    pruning" wants that to survive a colleague's stale personal file rather than lose to
    it. A personal override still works on every key the project file leaves open.

    "Names a key" means the key is literally in the file. A project file that never
    mentions `ignore` does not overrule your `"ignore": true` with a default — a value
    serde filled in is not a value anybody wrote down. This is why `--team` creates the
    file holding nothing but its `$schema` line.

    Run `devp config project` in a repository that has both and it prints an **Effective
    values** table naming, per setting, which file the value in force came from. That is
    printed rather than mirrored into `.devprune.json`: a copied value is a second copy
    free to drift from the first and then be believed.

    Either file may also carry a `prunable` section naming directories no adapter can
    recognise, each with the command that puts it back:

    ```json
    {
      "prunable": {
        "directories": [
          {
            "path": "tools/vendor",
            "rebuild": "make vendor",
            "why": "regenerated from tools/manifest.toml"
          }
        ]
      }
    }
    ```

    `rebuild` is required. If nothing has to rebuild the directory, say that —
    `"rebuild": "echo not needed"` is a legal answer and works on every platform. The
    directory also has to be one Git ignores and does not track: a declaration cannot
    make a tracked or un-ignored directory prunable, because "the project says it is
    disposable" is not the same as "Git can prove nothing of yours is in it". Add the
    path to `.gitignore` if it really is disposable. The command must start with the tool that does the work — `npm --prefix docs run build`,
    not `cd docs && npm run build` — because the first word is what gets checked against
    this machine, and a shell builtin like `cd` is refused everywhere. The rest of the
    command is checked too, wherever a manifest already in the tree can answer for it:
    `npm run build` is refused when `package.json` has no `build` script, `make vendor`
    when the `Makefile` has no `vendor` target, `uv run regen` when `pyproject.toml`
    lists no such entry point. Those are reads of the manifest, never a run of the
    command. A shape they cannot resolve — a pipeline, a variable, a tool with no
    manifest behind it — is allowed through on the tool check alone. These
    are pruned by the ordinary pass under the adapter name `declared`, so they appear in
    `devp status`, obey `--dry-run`, `--min-size` and `--only`, and go with the scheduled
    run.

    This section is the one part of either file that does **not** follow the precedence
    above: the two lists add up. A list is not a decision, so a team declaration never
    discards one you wrote yourself; naming the same path in both leaves one directory,
    with the committed `rebuild`.

    A declaration in the committed file is the whole team's, and a directory that is
    rebuildable on one machine can be holding something on another. `prunable.exclude`
    is the way to say so without editing a file everybody shares:

    ```json
    { "prunable": { "exclude": ["tools/vendor"] } }
    ```

    It is spelled the way a `path` is — `tools/vendor`, `tools/vendor/`,
    `./tools/vendor` and `tools\vendor` are one path — and it is honoured from whichever
    file names it, because a veto only ever deletes less. The entry it names leaves the
    pass entirely: not deleted, and not reported as a refusal either. Remove the
    exclusion and the declaration is back in force, with nobody having to write it again.

    The same list is your own never-prune list for the directories adapters find. A
    path named in `prunable.exclude` (and anything inside it, or any directory that holds
    it) is skipped by every adapter, by `devp status` and by `devp doctor`, not only by
    declared directories. It applies per repository, from `.devprune.json`. A directory
    called `.remember` is protected the same way in every repository with no entry
    needed: no adapter and no declaration will prune it, anything inside it, or a
    directory that has one directly inside.

    Naming one path in both lists is fine across the two files — that is the whole
    point of a veto. Inside a *single* file it is a typo, because the exclusion still
    wins and the declaration silently never runs, so `devp doctor` reports it:

    ```
    ! project.devprune.json: declares `tools/vendor` and excludes it in the same
      file. The exclusion wins, so the declaration never runs.
    ```

    **Where the file goes.** `.devprune.json`, `project.devprune.json` and
    `ignore.devprune.json` are read from the repository root and nowhere else, because
    every path inside them is relative to that root. A copy in a subdirectory parses
    cleanly, looks applied and does nothing — the worst kind of failure, since
    `git status` stays clean and nothing else will ever mention it. `devp doctor` walks
    the repository's own scan depth and warns about any it finds:

    ```
    ! Stray config: services/api/.devprune.json — these files are read from the
      repository root only, so this one does nothing.
    ```

    It is a warning and never an error, and `doctor` does not move the file: the paths
    inside are relative to wherever it currently sits, so moving it up a level silently
    changes what every one of them means.

    Because `project.devprune.json` is committed, a declaration is treated as a claim to
    be checked rather than an instruction to be followed. Before deleting one, dev-prune
    requires that the path is relative with no `..`, that it resolves to somewhere inside
    the repository even through a symlinked parent, that Git is tracking nothing inside
    it, that the first word of `rebuild` is a program on this machine, and — where a
    manifest in the tree can say — that the target that program was given is one the
    manifest defines. A claim that fails any of those is reported as
    `skipped_declaration` with the reason, and nothing is deleted.

    Neither file can widen what dev-prune is allowed to do. Both deserialize into the
    same eight keys, so a repository still cannot grant itself `allow_manifest_rewrite`
    or ask for a post-prune command — see
    [`docs/SAFETY_INVARIANTS.md`](SAFETY_INVARIANTS.md).
  - `config daemon [PATH] [enable|disable|status]`: Configure OS background scheduler globally or for workspace.
  - `config hook [PATH] [enable|disable|status] [--chain]`: Configure Git auto-registration hooks globally or for workspace.

    Git has exactly one global `core.hooksPath` and no way to chain two, so a tool that
    holds it shuts every other one out machine-wide. `--chain` is the way out: dev-prune
    takes the slot and writes, for each hook, a small shim that does its own work and then
    `exec`s the same-named hook in the directory it displaced. husky, pre-commit and
    lefthook keep firing, in order, with their own arguments and their own exit codes —
    a non-zero exit from the displaced hook is still a non-zero exit, so a pre-commit
    check that fails still blocks the commit. `devp hook uninstall` puts the original
    `core.hooksPath` back. It is opt-in (`auto_hooks_chain`, `false`) because rewiring
    another tool's Git configuration unasked is not something an install should do.

    The chain is a snapshot of the other tool's directory at install time. If that tool
    later adds a hook dev-prune has no shim for, that hook stops firing — `devp hook
    status` reports exactly which names have drifted, and `devp hook install --chain`
    rebuilds the chain.

    Both rewrite the whole `.devprune.json`, so both refuse a file that does not parse
    rather than starting from the defaults and taking every other override in it with
    them. Fix the file, or run `devp config project <PATH> --update` to reset it deliberately.

  - `config icon`: Register `*.devprune.json` with the OS file manager and write the icon files and JSON Schema into the config directory. On Linux this is a complete registration — a `shared-mime-info` package plus hicolor icons, honoured by Nautilus, Dolphin, Thunar, Nemo and PCManFM. On Windows, Explorer resolves icons from the last extension only, so `*.devprune.json` cannot be distinguished from any other `.json` without hijacking every JSON file on the machine; the config folder gets its own icon instead. On macOS a UTI must come from an application bundle, which a single binary is not. The command also prints an editor snippet you can paste yourself — it never edits your editor settings, your PATH, or your shell startup files.
- **Examples**:
  ```bash
  devp config get idle_days
  devp config set command_timeout_secs 1200
  devp config daemon status
  devp config . daemon disable
  devp config icon
  ```

#### Shorthands

`daemon`, `hook` and `icon` may be typed without the leading `config`, and the
enable/disable actions accept the words people reach for:

| You type | Runs |
| :--- | :--- |
| `devp hook install` | `devp config hook enable` |
| `devp hook uninstall` | `devp config hook disable` |
| `devp hook` | `devp config hook status` |
| `devp daemon on` / `devp daemon off` | `devp config daemon enable` / `disable` |
| `devp icon` | `devp config icon` |

Accepted action words: `enable` / `install` / `on`, `disable` / `uninstall` / `remove` /
`off`, and `status` / `show`. Anything else is rejected with an error — a mistyped
action never silently degrades into a status report.

---

## 🤖 Machine-readable output (`--json`)

`devp run --json`, `devp status --json`, `devp stats --json` and `devp caches --json` each
emit exactly one JSON document on stdout and nothing else. `status --json` and
`stats --json` make no changes of any kind — not even to the registry file — and
`caches --json` never touches anything but the sizes it reads.

Every document carries `schema`, an integer that increases only when a consumer would
have to change to keep working: a field removed, renamed, or given a new meaning. **Adding
a field does not bump it**, so parse permissively and ignore what you do not recognise.
The current version is `1`.

When `--json` is run interactively — stdout is an actual terminal, not a pipe or a
redirect — the document is also copied to the clipboard, and a dimmed
`(also copied to your clipboard)` note goes to stderr. Piped output, the way scripts and
agents consume `--json`, is untouched: stdout carries the document and nothing else, no
clipboard is involved, and nothing extra is printed. The copy uses the platform tool
(`clip` on Windows, `pbcopy` on macOS, `wl-copy`/`xclip`/`xsel` on Linux) and is skipped
silently when none is available.

### `devp run --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "run",
  "dry_run": true,
  "results": [
    {
      "repository": "~/Code/api",
      "adapter": "pnpm",
      "directory": "node_modules",
      "status": "skipped_dry_run",
      "bytes": 481296384,
      "shared_bytes": 0   // bytes hardlinked into a pnpm/bun store — excluded from `bytes`
      // "message"     — present on the statuses that carry detail: `lockfile_error`,
      //                 `activity_check_error`, `delete_error`, `config_error`,
      //                 `skipped_symlink`, `skipped_declaration`, `skipped_nested_repo`,
      //                 `skipped_drive`
      // "fix_command" — present only on `lockfile_error`, and only when the fix is a
      //                 single mechanical command an agent can run unattended
    }
  ],
  "summary": {
    "bytes_freed": 0,          // only actual deletions; a dry run always reports 0
    "bytes_reclaimable": 481296384,
    "directories_pruned": 0,
    "errors": 0                // lockfile_error + activity_check_error + delete_error + config_error
  },
  // Only on the bulk `--dry-run` document, and only when there is something to say:
  // opt-in build adapters that detect() in registered repositories but are switched
  // off, so the pass above could not examine them. Repositories the pass skips
  // (disabled, `--except`, ignored, missing) are not counted. Additive: absent
  // entirely when empty, and never present on a real pass or a targeted `devp run <path>`.
  "recommendations": [
    {
      "adapter": "cargo",
      "setting": "enable_cargo",
      "command": "devp config set enable_cargo true",
      "repositories": 3,
      "tools_missing": [],       // what this ecosystem needs and PATH lacks, e.g. ["cargo"]
      "install_hint": null      // one install command or link when something is missing, else null
    }
  ],
  // Only when `cache_auto_trim` is on, on a dry run and on a whole-registry pass.
  // Additive: absent entirely while the setting is off. `status` is "would_clear" (a
  // dry run, or a manual run nobody confirmed), "cleared", "partial" or "failed"; the
  // last two carry "problem". "freed_bytes" is measured after the clear, not assumed.
  "cache_trim": {
    "limit_gib": 20,
    "dry_run": false,
    "freed_bytes": 34359738368,
    "caches": [
      {
        "manager": "go",
        "kind": "build cache",
        "path": "~/.cache/go-build",
        "bytes": 34359738368,
        "command": "go clean -cache",
        "status": "cleared",
        "freed_bytes": 34359738368
      }
    ]
  },
  // Only when Git refused to read at least one repository's owner, so its age was
  // unknown and nothing in it was pruned. Additive: absent otherwise. `needs_consent`
  // is always true: the fix writes the user's global Git config, so show `paths` and
  // ask before running `fix_command`.
  "git_ownership": {
    "paths": ["D:/Code/restored-api"],
    "fix_command": "devp trust --fix-ownership --yes",
    "needs_consent": true
  }
}
```

The human dry-run report carries the same information as a closing
`Detected, but switched off` section, one line per adapter with the enable command.
`devp config set recommendations false` drops both the section and the JSON key,
which fits the additive contract: consumers already handle the key being absent.

| `status` | Meaning |
| :--- | :--- |
| `pruned` | The directory was deleted. |
| `skipped_dry_run` | A candidate, left in place because this was a dry run. |
| `skipped_active` | The repository has been touched inside its idle window. |
| `skipped_adapter_window` | The repository is idle past `idle_days`, but this adapter waits longer — `build_idle_days` for the opt-in build adapters, or its `adapter_idle_days` entry — and that window is not met yet. One row per held adapter, with `-` for the directory: nothing under it was examined. `--ignore-idle` overrides. |
| `skipped_symlink` | The directory is (or contains) a symlink, so deleting it could reach outside the project. Left in place; `message` names the link. |
| `skipped_declaration` | A directory named in `prunable.directories` did not pass its checks — it leaves the repository, holds Git-tracked files, or its `rebuild` command names a tool this machine does not have or a target the tool's own manifest does not define, or Git did not answer the ignore and tracked-file checks within two minutes (the rest of that repository's declarations are then refused unexamined). Left in place; `message` says which. Not counted in `summary.errors`: nothing was attempted. |
| `skipped_nested_repo` | The directory holds a git repository of its own — a vendored checkout, a pip `-e git+…` install under `.venv/src/` — so deleting it could destroy work no lockfile rebuilds. Left in place; `message` names the nested repository. Not counted in `summary.errors`: it is a permanent fact of the repository, not a failure of the pass. |
| `skipped_drive` | Just before this repository would have been touched, the drive at its root was not the one it was registered on (swapped, unplugged, or no longer readable), or the path is inside WSL and a Windows devp does not touch those. Nothing was changed; `message` reads `drive for <repository> changed or is no longer connected, skipped`. Not counted in `summary.errors` and the exit code does not change. Additive: a consumer that does not know the status can treat it as a skip. |
| `ignored` | The repository sets `"ignore": true`, or has an `ignore.devprune.json`. |
| `no_bloat` | Nothing to delete. |
| `disabled` | The registry entry is disabled. |
| `path_missing` | The registered repository path no longer exists on disk. If the repository was moved rather than deleted, `devp link` at its new location adopts this entry and the row goes away, and the scheduled pass does the same for a repository it finds anywhere with a matching root commit; `devp unlink --missing` clears the ones that are genuinely gone, and the registry drops one itself after 30 days of absence while its drive or share is present. |
| `not_a_repo` | The registered path still exists on disk but no longer holds a `.git` — the clone was deleted and recreated by hand, or a worktree `git worktree prune` removed. Informational, never counted in `summary.errors`: `devp unlink <path>` drops the entry. (`--missing` would not — the directory is still there.) Left alone, the registry drops it after 30 days. |
| `lockfile_error` | The lockfile could not be verified, so nothing was deleted. |
| `activity_check_error` | The idle check itself failed, so idleness could not be proven and nothing was deleted. Counts as an error. |
| `delete_error` | Deletion was attempted and failed. |
| `config_error` | `.devprune.json` or `project.devprune.json` does not parse; the repository was not touched. |

### `devp status --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "status",
  "config_path": "~/.config/dev-prune/registry.json",
  "integrations": { "daemon": "...", "git_hooks": "..." },
  "settings": { "idle_days": 15, "min_size_mb": 0, "update_check": true /* ... */ },
  "top": 10,  // present only when --top was passed; `repositories` is trimmed, `totals` is not
  "totals": {
    "repositories": 12,
    // Registered but on a drive that is not connected. Counted in `repositories`, and in
    // no other total. Always present, 0 when every drive is connected.
    "inactive_repositories": 0,
    "candidates": 3,
    "reclaimable_bytes": 4812963840,
    "historical_bytes_freed": 0,
    "prune_passes": 0,  // passes that deleted something — not repositories, not directories
    // null until this machine has timed a restore. `covered_bytes` is the part of
    // `reclaimable_bytes` whose adapters have been timed here — quote `seconds` as a
    // whole answer only when the two match.
    "restore_estimate": { "seconds": 873, "covered_bytes": 4812963840, "samples": 23 }
  },
  "repositories": [
    {
      "path": "~/Code/api",
      "state": "candidate",
      "enabled": true,
      // The idle threshold this repository is held to. Usually the configured
      // setting; when every bloat-bearing adapter waits behind a longer unmet
      // window (`build_idle_days` / `adapter_idle_days`), it is the lowest of
      // those windows instead — compare against it, not against the config.
      "idle_days": 15,
      "last_activity": "2026-05-02T09:14:00+00:00",  // null if none could be determined
      "last_pruned_at": null,
      "added_at": "2026-04-11T18:22:31+00:00",
      "adapters": ["pnpm"],
      "reclaimable_bytes": 481296384,
      "restore_estimate_secs": 96,  // null when no adapter here has ever been timed on this machine
      "directories": [{ "name": "node_modules", "path": "~/Code/api/node_modules", "bytes": 481296384, "shared_bytes": 0 }],
      // AI-assistant tool output at the repository root, always present, empty when
      // neither is here. Report-only: never folded into `reclaimable_bytes` or
      // `directories`, and never a `run` candidate. See "Tools" below.
      "tools": [{ "name": "graphify", "path": "~/Code/api/graphify-out", "bytes": 1319413760 }],
      // What the inspector pane shows. Every key below is always present: null or empty
      // where there is nothing to say.
      "why_not_candidate": null,  // a sentence when a prune would leave it alone, null for a candidate
      "restore_command": "devp restore ~/Code/api",  // null when there is nothing to put back
      "identity": "9f2c1e0a4b7d",  // root-commit identity, null for a repository registered before 1.4.0
      "volume": { "id": "C:", "label": "System" },  // null when no volume has been recorded
      "missing_since": null,  // RFC 3339, set while the path is missing
      "lockfiles": [{ "adapter": "pnpm", "files": ["pnpm-lock.yaml"] }],
      "commits_per_week": [0, 2, 5 /* ... 26 weeks, oldest first */],  // null when git would not read the history
      "largest": [{ "name": "node_modules/.pnpm/typescript@5.4.5", "bytes": 62914560 }]
      // "error" — present only when `state` is `config_error`, carrying the parse failure
    }
  ],
  // Repositories on a drive that is not connected, sorted by drive and then path. Not in
  // `repositories`: nothing about them is known. Always present, empty when every drive
  // is connected.
  "inactive": [{ "path": "E:\\Code\\old-api", "drive": "E:" }],
  // What the last scheduled pass did. Absent until one has been recorded; a manual
  // `devp run` never writes it. The same data as `last-scheduled-pass.json` in the
  // config directory.
  "last_scheduled_pass": {
    "started_at": "2026-12-05T03:00:02+00:00",
    "finished_at": "2026-12-05T03:01:40+00:00",  // null while it is still running
    "state": "finished",  // running | finished | failed | skipped
    "message": null,  // why the pass failed or was skipped
    "devp_version": "1.25.0",
    "devp_path": "~/.local/bin/devpw",
    "settings": { "idle_days": 15, "check_interval_days": 2, "allow_manifest_rewrite": false,
                  "command_timeout_secs": 600, "min_size_mb": 0, "require_confirmation": true,
                  "auto_update": true },  // null when the pass ended before the registry was read
    "bytes_freed": 481296384,
    "repositories": [
      { "path": "~/Code/api", "directory": "node_modules", "adapter": "pnpm",
        "outcome": "pruned",  // pruned | skipped | failed
        "reason": "Idle for 31 days." }
    ]
  }
}
```

The inspector keys, `last_scheduled_pass` and the `untrusted_owner` state are additive in
the same way. `inactive` and `totals.inactive_repositories` are additive: `schema` stays `1`, and every
existing field is unchanged. `devp run --json` leaves inactive repositories out of its rows
and totals, the same as its human output.

`state` is one of `candidate`, `active`, `ignored`, `no_bloat`, `path_missing`,
`config_error`, or `untrusted_owner`. The last means Git refuses to read the folder
because another account owns it; `why_not_candidate` says so and names
`devp trust --fix-ownership`. A repository on a drive that is not connected has no `state` because it
is not in `repositories`; it appears in `inactive`. `last_activity` is the later of the last commit and the newest source file
mtime — the same value the idle decision uses, so the two can never disagree.

#### Tools

`tools` reports `graphify-out/` and `.understand-anything/` when either sits at a
repository's root: graphify's and understand-anything's own output directories.
Neither has a lockfile proving it can be rebuilt for free: doing so re-runs the tool's
extraction passes, LLM calls included. So `devp status` reports the size and stops
there. A tool footprint is never counted in `reclaimable_bytes`, never listed in
`directories`, and never offered to `devp run`, dry-run or otherwise. Detection is
root-only; a tool configured to write its output somewhere else is not found.

### `devp status --drift --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "status --drift",
  "drift": [
    {
      "repository": "~/Code/api",
      "project": ".",              // project path relative to the repository root
      "adapter": "venv",
      "directory": ".venv",
      "unrecorded": ["sneaky-pkg"],
      "record_command": "pip freeze > requirements.txt"
    }
  ],
  "summary": {
    "projects_with_drift": 1,
    "unrecorded_packages": 1
  }
}
```

`drift` is sorted by repository, project, adapter and directory, so the same machine
produces the same document twice. An empty `drift` array with both summary counts at `0`
is the healthy state. Exit code is `0` either way — drift is a report, not a failure.

### `devp stats --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "stats",
  "history_starts_at": "1.1.0",  // the version that began recording the two sections below
  "detail_starts_at": "1.17.0",  // the version that began recording by_manager and by_trigger
  "lifetime": {
    "bytes_freed": 6772391936,
    "cache_bytes_freed": 3221225472,  // `devp caches clear <manager>`; never added to bytes_freed
    "container_bytes_freed": 21716742964,  // `devp caches clear <engine>`; never added either
    "prune_passes": 9,           // same number and same meaning as totals.prune_passes above
    "repositories": 12
  },
  "last_prune": {                // null if nothing has ever been pruned
    "at": "2026-08-11T14:02:55+00:00",
    "bytes_freed": 812963840,
    "directories": 4
  },
  "recent_passes": [             // newest first, capped at 50 passes; empty before 1.1.0
    { "at": "2026-08-11T14:02:55+00:00", "bytes_freed": 812963840, "directories": 4, "repositories": 2 }
  ],
  "repositories": [              // biggest first; bytes_freed is only recorded from 1.1.0
    { "path": "~/Code/api", "bytes_freed": 481296384, "last_pruned_at": "2026-08-11T14:02:55+00:00" }
  ],
  "by_manager": {                // pruning only — caches and containers are not in here
    "passes_not_counted": 4,     // passes with no directory list, so with no manager either
    "managers": [                // biggest first; every manager, not the ten the report ranks
      { "manager": "npm", "bytes_freed": 43146117120, "directories": 22 }
    ]
  },
  "by_trigger": {
    "passes_not_counted": 5,     // passes with no trigger; not the same number as above
    "triggers": [                // always all three, including the ones at zero
      { "trigger": "manual", "bytes_freed": 14495514624, "passes": 5 },
      { "trigger": "scheduled", "bytes_freed": 28650602496, "passes": 12 },
      { "trigger": "dashboard", "bytes_freed": 0, "passes": 0 }
    ]
  }
}
```

`by_manager` and `by_trigger` are summed from the prune log, so they are bounded by
`detail_starts_at`, not by `history_starts_at`. The two `passes_not_counted` figures are
different numbers on purpose: the newest pre-log pass still has its directory list, so it
can be attributed to a manager but never to a trigger.

`lifetime.bytes_freed` and `lifetime.prune_passes` have been accumulating since 1.0.0.
`recent_passes` and the per-repository `bytes_freed` were not recorded before 1.1.0, so on
an upgraded machine they start from zero while the lifetime figures do not — which is what
`history_starts_at` is there to tell a consumer.

`lifetime.cache_bytes_freed` is a third vintage again: recorded from **1.9.0** onward, and
`lifetime.container_bytes_freed` a fourth, from **1.17.0**. Both are zero until the first
clear of that kind after upgrading, and both are deliberately their own key rather than
part of `bytes_freed`. All three are bytes dev-prune gave back, and none of them cost the
same to undo: what pruning frees costs one reinstall in one repository, what emptying a
shared cache frees costs a download in every project on the disk, and what clearing a
container store frees costs a pull of the whole layer stack. A consumer that wants the
grand total is welcome to add them; one that does not would have had no way to separate
them again.

### `devp history --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "history",
  "detail_starts_at": "1.17.0",  // the version that began recording `removed` below
  "passes": [                    // newest first; `pass` is stable under --pass N
    {
      "pass": 1,                 // the number `devp history --pass N` takes
      "at": "2026-09-01T07:02:11+00:00",
      "bytes_freed": 1610612736,
      "directories": 1,
      "repositories": 1,
      "detail": true,            // false = recorded before 1.17.0, `removed` absent
      "trigger": "manual",       // "manual" | "scheduled" | "dashboard"
      "argv": ["run", "--min-size", "500", "--except", "api"],
      "command_line": "devp run --min-size 500 --except api",
      "dev_prune_version": "1.17.0",
      "removed": [
        {
          "repo_path": "/home/you/Code/ml",
          "directory": ".venv",
          "adapter": "uv",
          "bytes_freed": 1610612736,
          "runtime": "3.12"      // null when the adapter reports no runtime version
        }
      ]
    },
    {
      "pass": 4,                 // a pass from before the log existed
      "at": "2026-07-01T03:00:00+00:00",
      "bytes_freed": 5368709120,
      "directories": 11,
      "repositories": 4,
      "detail": false            // no trigger, no argv, no `removed`
    }
  ]
}
```

`detail` is the field to branch on, and it is there so that "this pass deleted nothing" and
"nobody wrote down what this pass deleted" are not the same shape. A pass with
`detail: false` predates 1.17.0: its four totals came from the registry, which has always
kept them, and everything else about it was never recorded. A pass with `detail: true`
always carries `trigger`, `argv`, `command_line`, `dev_prune_version` and `removed`, and a
`removed` of `[]` on such a pass genuinely means it deleted nothing.

`argv` is the arguments as they were parsed, unjoined; `command_line` is the same thing
rendered back for a human, with any argument containing a space quoted. Use `argv` to match
on a flag and `command_line` to print.

`--pass N` filters this document to one entry without renumbering it, so `pass` in the
output is always the number you would pass back in. `--export` writes exactly this document
to a file.

### `devp caches --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "caches",
  "caches": [
    {
      "manager": "uv",
      "kind": "cache",
      "path": "~/.cache/uv",
      "bytes": 17448304640,
      "clear_command": "uv cache prune",
      "volume": "/",
      "cap_gb": 10,
      "over_cap": true,
      "dependents": 3
      // "volume" — the drive or filesystem this cache sits on (`V:\` on Windows,
      //   a mount point elsewhere), so a consumer can group by it without deriving a
      //   mount table from `path`. Absent where dev-prune cannot tell
      // "note" — present only when clearing this cache costs more than time
      // "cap_gb"/"over_cap" — present only when `cache_max_gb` sets a cap for this
      //   manager, so a report with no caps set is byte-identical to one from 1.7.0
      // "over_limit"/"auto_trim_eligible": on every row: whether this cache alone is
      //   past `cache_limit_gib`, and whether the scheduled pass could ever trim it
      // "dependents" — how many registered repositories use this cache's adapter.
      //   Absent where dev-prune cannot attribute the cache to any adapter: a
      //   `"dependents": 0` on such a row would read as "safe to clear"
    }
  ],
  "containers": [
    // Absent entirely under `--volume`, for the same reason `registered_repositories`
    // is absent when there is no registry: an engine reports its disk from inside a VM
    // image with no path on this filesystem, so it belongs to no drive and was never
    // measured. A `"containers": []` would claim there are none installed.
    // One entry per container engine installed — the same shape as
    // `devp caches containers --json` below. Outside `summary.total_bytes` on
    // purpose: container disk is not a package manager cache and dev-prune will
    // never clear it, so a consumer summing one figure for "what `devp caches
    // clear` could free" must not pick it up. Empty on a machine with no engine.
    {
      "engine": "docker",
      "available": true,
      "rows": [
        {
          "kind": "Images",
          "total": 41,
          "active": 9,
          "bytes": 40120000000,
          "reclaimable_bytes": 31440000000
        }
      ],
      "total_bytes": 40120000000,
      "reclaimable_bytes": 31440000000
    }
  ],
  "summary": {
    "total_bytes": 29268434944,
    "count": 9,
    "registered_repositories": 12
    // "registered_repositories" — the denominator behind every "dependents"
    //   field. Present only when there was a registry to count, so a consumer
    //   that finds it absent knows the counts are missing because nothing could
    //   be counted, not because nothing uses these caches.
  }
}
```

`caches` is ordered largest first, the same as the table. Only caches that exist on the
machine appear, so `count` is a count of what was found rather than of what was looked
for. `clear_command` is the manager's own command — what `devp caches clear <manager>`
executes for every row but `maven`, where it is printed for a human and nothing else.
`devp caches` itself runs none of them: this document is a report.

`containers` and `summary` are independent totals of two different things. Adding them
together is always wrong: `summary.total_bytes` answers "what could `devp caches clear`
free", and every byte under `containers` is a byte it will not.

### `devp caches containers --json`

Also what `devp caches docker --json` and `devp caches podman --json` emit — one command,
narrowed by which engines it was asked about.

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "caches containers",
  "engines": [
    {
      "engine": "docker",
      "available": true,
      "rows": [
        {
          "kind": "Images",
          "total": 41,
          "active": 9,
          "bytes": 40120000000,
          "reclaimable_bytes": 31440000000
        },
        {
          "kind": "Build Cache",
          "total": 41,
          "active": 0,
          "bytes": 6750000000,
          "reclaimable_bytes": 6750000000
        }
      ],
      "total_bytes": 46870000000,
      "reclaimable_bytes": 38190000000
    },
    {
      "engine": "podman",
      "available": false,
      "reason": "Cannot connect to Podman. Please verify your connection to the Linux system"
      // An engine that is installed and did not answer. No size keys at all — absent,
      // not zero: "Podman is holding nothing" and "dev-prune could not find out" are
      // different answers and a consumer has to be able to tell them apart.
    }
  ],
  "kubernetes_contexts": ["kind-dev", "minikube"],
  "summary": {
    "total_bytes": 46870000000,
    "reclaimable_bytes": 38190000000,
    "engines": 2
  }
}
```

An engine that is **not installed** does not appear at all. A consumer looping over
`engines` is asking what is on this machine, and a row for every engine that is not would
make every machine look like it had three.

`kubernetes_contexts` carries names and no sizes, for the same reason the report does: a
local cluster's disk already belongs to one of the engines above.

There is deliberately **no `clear_command` or prune field anywhere in this document**,
unlike `devp caches --json`. The prune commands are printed in the human report because a
person reads them and decides; a field here would hand an agent an argv for `docker system
prune --volumes`, and no key in this contract should be one command substitution away from
deleting a database.

### `devp caches clear --json`

Requires `--yes` (or `--dry-run`): a prompt on a pipe is a hang, and the notice that
replaces it would land inside the document. An engine name produces a different document —
see [below](#devp-caches-clear-engine---json).

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "caches clear",
  "dry_run": false,
  "caches": [
    {
      "manager": "npm",
      "kind": "cache",
      "path": "~/.npm/_cacache",
      "bytes_before": 2147483648,
      "bytes_after": 0,
      "freed_bytes": 2147483648,
      "cleared": true,
      "partial": false
      // "error" — present only on a row that could not be cleared, with the reason
      // "partial" — true when the row failed but the cache is smaller than it was, so
      // `freed_bytes` is above zero beside an `error`; `cleared` stays false on that row
    }
  ],
  "kept": [
    // Reported, sized, and deliberately not emptied. Empty for most machines; a Maven
    // local repository is the only thing that appears here.
    {
      "manager": "maven",
      "kind": "local repository",
      "path": "~/.m2/repository",
      "bytes": 8589934592,
      "clear_command": "rm -rf ~/.m2/repository",
      "reason": "…why dev-prune will not run it…"
    }
  ],
  "summary": {
    "freed_bytes": 2147483648,
    "count": 1,
    "failed": 0
  }
}
```

`freed_bytes` is measured — the cache is sized again afterwards and the document reports
`bytes_before - bytes_after` — because `pnpm store prune` and `uv cache prune`
deliberately keep what is still referenced. With `--dry-run` the shape is the plan
instead: `"dry_run": true`, and each row carries `bytes` and `clear_command` rather than
a before/after pair. `kept` has the same shape in both and is usually empty — read it,
or a Maven local repository will look like a machine that simply has none. Exit code is
`1` if `summary.failed` is non-zero. A row with `"partial": true` counts in
`summary.failed` like any other failure, and its freed bytes are still in
`summary.freed_bytes`, so a consumer that reads only the total sees the space that came back
and one that reads `failed` sees that the clear did not finish.

### `devp caches clear <engine> --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "caches clear",
  "dry_run": false,
  "engine": "docker",
  "steps": [
    {
      "command": "docker builder prune -a -f",
      "reclaims": "build cache",
      "ran": true
      // "error" — present only on a step that did not finish, with the engine's own words
    }
  ],
  "summary": {
    "bytes_before": 23219981517,
    "bytes_after": 1503238553,
    "freed_bytes": 21716742964,  // before minus after, never the sum of the steps
    "failed": 0,
    "volumes_untouched": true
  }
}
```

`freed_bytes` is `system df` before minus `system df` after. It is deliberately not the
sum of what each command reported: container layers are shared, so those add up to more
than the disk ever held.

`volumes_untouched` is stated rather than left to be inferred. It is the one promise this
command makes about what it did *not* do, and a consumer should be able to check it
without reading the argv table inside the binary. It is always `true`; a document without
it is from a version that could not make the promise. `--include-volumes` does not bend
this: that flag refuses `--json`, so no run that offered volumes ever produces this
document, and the key never has a second value.

### `devp trust --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "trust",
  "guarantees": [
    {
      "key": "lockfile_verification",
      "subject": "Lockfile verification",
      "state": "Required before every delete",
      "verdict": "guaranteed"
    }
  ],
  "machine": [
    {
      "key": "auto_update",
      "subject": "Auto-update",
      "state": "Off — updates only when you run `devp update --install`",
      "verdict": "safe"
    }
  ],
  "binaries": [
    {
      "role": "managed",
      "name": "dev-prune.exe",
      "path": "%APPDATA%/dev-prune/bin/dev-prune.exe",
      "channel": "install script",
      "sha256": "78feef18a95fa15c7a8c3288f220055fcfa0f75d1635f5370697c8878ffdbc1a",
      "version": "1.25.0",
      "marker": "latest release",
      "running": true,
      "scan_report": "https://www.virustotal.com/gui/file/78feef18a95fa15c7a8c3288f220055fcfa0f75d1635f5370697c8878ffdbc1a",
      "note": null
    }
  ],
  "summary": {
    "widened": [],
    "widened_count": 0
  }
}
```

`guarantees` and `machine` stay separate arrays because they are different kinds of
claim — one is structural, one is a reading off this machine — and flattening them would
let a consumer treat a setting as a promise. `key` is the stable identifier and `verdict`
is one of `guaranteed`, `safe`, `widened` or `neutral`; `state` and `subject` are prose
and may be reworded. `summary.widened` lists the subjects whose verdict is `widened`, so
`jq -e '.summary.widened_count == 0'` is a usable CI assertion.

`binaries` lists every executable dev-prune owns, the running one first with `running`
set. `role` is one of `managed`, `alias`, `windowless` or `other` — `other` is whatever
is answering when it is none of the managed set, which is the normal case for a
`cargo install` or an `npx` run. `sha256` is a field of its own rather than part of a
sentence because the point of it is to be compared against a published `.sha256` by
something that is not a human; it is `null`, never `""`, when the file could not be
read, because absent and empty are different answers. `scan_report` is a VirusTotal
lookup URL for that digest, not a submission — nothing is uploaded.

`version` is the release that copy was built as, read out of the file's own bytes — the
report never runs anything it lists. It is `null` for anything built before 1.17.0,
which is when builds began carrying a version somewhere a reader could find it without
executing them. `marker` is `"latest release"` when that version matches the newest
release the last update check found, `"newest here"` when no check has run (or the
newest release is newer than everything installed) and this is simply the highest
version on the machine, and `null` otherwise. The two words are different claims on
purpose: one is about the project, the other only about this disk.

### `devp installs --json`

```jsonc
{
  "schema": 1,
  "version": "1.25.0",
  "command": "installs",
  "installs": [
    {
      "path": "~/.cargo/bin/dev-prune",
      "canonical_path": "~/.cargo/bin/dev-prune",
      "channel": "cargo",
      "version": "1.25.0",
      "on_path": true,
      "path_position": 3,
      "roles": ["shell"],
      "launcher_only": false
    }
  ],
  "scheduler_target": "~/.config/dev-prune/bin/dev-prune",
  "hook_target": null,
  "summary": { "count": 1, "consistent": true },
  "note": "devp looks in every PATH folder and in ..."
}
```

`roles` holds any of `shell` (first on `PATH`, what a new shell runs), `scheduler`, `hook`
(the Git hook shims) and `running` (the copy that answered this command). `channel` is
the same word `devp doctor` uses: `cargo`, `npm`, `install script` and so on, or
`standalone` for a file no package manager claims. `version` is `null`, never `""`, for a
copy that did not answer `--version` in time. `launcher_only` marks a lone `devpw.exe`,
the scheduler's windowless launcher on Windows, which is evidence of an install but not
a command anyone types. `summary.consistent` is `false` when the table would print its
one-sentence warning. `note` states the limit of the search, and it is part of the
document so a consumer cannot read an empty list as "nothing exists anywhere". The
document only gains keys from here on; nothing in it is renamed or removed.

Every document is emitted to stdout; diagnostics go to stderr, so `devp status --json |
jq` is always safe. Exit codes are unchanged by `--json`.

---

### 9. `devp restore [PATH] [--last-run]`
- **Description**: Detects applicable package manager lockfiles (`package-lock.json`, `pnpm-lock.yaml`, `uv.lock`, `Cargo.lock`, `go.sum`) and re-installs missing dependencies (`npm ci`, `pnpm install`, `uv sync`, etc.). Mirrors pruning: every project in the tree is restored, each by its own manager.
- **Flags**:
  - `--last-run` — restore exactly what the most recent prune pass deleted, across every repository it touched, and nothing else. Each prune records what it removed; a pass that deleted nothing leaves the previous record intact, and a `--dry-run` records nothing at all. Fails if no pass has been recorded yet. Cannot be combined with a `PATH` — silently ignoring the path would restore the wrong thing.
- **Python interpreters**: pruning a virtual environment records which Python built it, read from the environment's own `pyvenv.cfg`. `--last-run` rebuilds on that interpreter — `py -3.12` on Windows, `python3.12` elsewhere, `uv sync --python 3.12` under uv, `poetry env use` under poetry — because a 3.12 environment rebuilt on 3.14 resolves different wheels and fails later as an import error nobody traces back to a restore. If that interpreter is installed it is used and the restore says so. If it is not, the restore asks **once for the whole pass**, defaults to no, and prints the `uv python install 3.12` line that fixes it properly. Directories pruned before 1.4.0 recorded no interpreter and restore exactly as they always did.

- **Run lock**: a restore takes the same device-wide lock as a prune pass. While a pass holds it, `devp restore` prints who holds it and exits `1`; wait for that pass to finish and run the restore again. See [One devp per device](BACKGROUND_AUTOMATION.md#one-devp-per-device).
- **Examples**:
  ```bash
  devp restore
  devp restore ~/Code/my-app
  devp restore --last-run       # undo the last prune pass
  ```

---

### 10. `devp update [--offline | --install | --channels]`
- **Description**: Prints the installed version, asks GitHub for the latest release, and shows the upgrade command for how you installed it. When a newer release exists and stdin is a terminal it then asks `Install vX.Y.Z now? [y/N]` — Enter leaves the binary alone, `y` runs the same download-verify-replace that `--install` does. Run from a script or a pipe it never asks and only prints the command. The release check reads the `Location` header of `https://github.com/Life-Experimentalist/dev-prune/releases/latest` and follows nothing; it deliberately avoids `api.github.com`, whose sixty-requests-an-hour limit per unauthenticated address once turned the check into a `403`.
- **Flags**:
  - `--offline` — skip the release check for this run without changing the setting.
  - `-y`, `--yes` — answer the install prompt with yes. `devp update -y` is the version report followed by the upgrade when there is one, and just the report when there is not.
  - `--channels` — print the upgrade command for every channel dev-prune ships through, not only the one that owns this copy. Reads nothing, writes nothing, opens no connection, and cannot be combined with `--offline` or `--install`. It is the answer to "how do I upgrade the copy on the *other* machine", which the default output deliberately does not try to guess.
  - `--install` — perform the upgrade without the report or the prompt. It downloads the release binary for this platform straight from GitHub Releases, verifies it against the SHA-256 sidecar published beside it, and writes it to every copy this installation runs: the managed binary under the config `bin` directory, its `devp` alias, the windowless `devpw` scheduler twin, and the running binary if that is a different file — unless that file lives in a directory WinGet, Scoop or Homebrew owns, which each replace wholesale on upgrade, so writing into one produces a copy the next upgrade throws away. **Nothing is installed if the checksum does not match.** The managed copy is the one whose failure aborts the upgrade — it is what the git hooks and the scheduler invoke — and a copy in a directory this process cannot write is reported rather than fatal.

    The `devpw` scheduler twin is a separate `[[bin]]` image, so the console bytes cannot become it: it gets its own release asset (`devpw-v<version>-windows-<arch>.exe`), verified against its own SHA-256 sidecar, and is refreshed wherever a twin already exists. A twin the download cannot bring forward is a warning, not a failure: the scheduled pass keeps running the version it has until `devp update --install` or `devp doctor --fix` succeeds. And `--install` on a copy already at the latest release still reconciles a stale twin up to the running version, because the incident this exists for is exactly that shape: consoles current, `devpw.exe` releases behind, every scheduled pass silently running old code.

    The package manager that delivered the first copy is deliberately *not* run. Its record of the installed version therefore goes stale, and the one command that resyncs it (`cargo install dev-prune --force`, `npm install -g dev-prune@latest`, `bun add -g dev-prune@latest`, `pnpm add -g dev-prune@latest`, `yarn global upgrade dev-prune`, `uv tool upgrade dev-prune`, `pipx upgrade dev-prune`, `pip install --upgrade dev-prune`, `winget upgrade --id VKrishna04.dev-prune`, `scoop update dev-prune`, `brew upgrade dev-prune`) is printed after a successful install. Run it or don't — the binaries are already current either way. `devp update --channels` prints the same table without checking anything.

    Falls back to that channel's own upgrade command when the release publishes no binary for this platform or the download fails, so a release-page outage costs the fast path and not the upgrade. The channel is detected from where the binary lives, by the one classifier `devp doctor` and `devp uninstall` also read: the managed `bin` directory means the installer script, `.cargo` means cargo (`cargo binstall` when available, `cargo install` otherwise), `~/.bun` means bun, pnpm's and Yarn's global directories mean pnpm and yarn, any other `node_modules` tree means npm, uv's tool directory means `uv tool upgrade`, a `pipx` venv means `pipx upgrade`, a `pip` script beside the binary means `pip install --upgrade`, and a WinGet, Scoop or Homebrew package directory means that manager's own upgrade; an unrecognised location prints every channel's command instead. It refuses under `DEV_PRUNE_OFFLINE`, cannot be combined with `--offline`, and does nothing when the installed build is already the latest.

    **The three npm-compatible clients are each their own channel.** dev-prune's npm package is a dispatcher plus one binary package per platform, so a global install through any client puts the executable inside a `node_modules` tree — which is npm's own fingerprint. bun, pnpm and Yarn are therefore checked first, by their own directories. Getting this wrong is not cosmetic: running `npm install -g` against a copy bun installed adds a *second* copy under npm's prefix and leaves bun's, still on `PATH`, at the old version.
- **`auto_update`** (`true` by default): a newer release installs itself at the end of a prune pass, once the release check has found one. `devp config set auto_update false` stops it. Only the download-and-replace half runs here — the same verified download `--install` uses; the package-manager fallback deliberately does not, because this path runs unattended (from the scheduler, from a git hook) and a package manager can prompt for elevation or pull in upgrades nobody asked for. On WinGet, Scoop and Homebrew it does nothing at all: those managers replace their whole package directory on upgrade, so new bytes written there would be silently reverted, and the one-line notice naming their upgrade command is printed instead. A failed upgrade warns and never fails the pass. **An upgrade never interrupts the scheduled pass**: the scheduler runs the managed copy under the config `bin` directory, package managers replace binaries by atomic rename (a running pass keeps its loaded image), and the managed copy and hidden `devpw` twin refresh themselves from the new binary on their next healthy run.
- **`version_lock`** (`false` by default): the one setting that outranks all of this. `devp config set version_lock true` pins this copy to the version it is, and from then on `auto_update` does not run however it is set, `--install` refuses before it touches the network, [`devp install --channel`](#19-devp-install---channel-name---dry-run) refuses because moving channels installs the latest release through the new manager, and re-running the install one-liner leaves the binary exactly where it finds it. It is deliberately not bypassable: no flag, no environment variable. `devp config set version_lock false` is the way back, and it has to be typed. Every path that stands down prints the pin and that command rather than going quiet, because a lock that silently does nothing is indistinguishable from an update path that has broken. `devp doctor` reports it as a note, and stops warning that you are behind while it is on — being behind is the state that was asked for. It exists for machines that have to keep shipping the same tool for months: a CI image, a reproduction that stops reproducing the moment the tool changes underneath it, a build box somebody else re-provisions.
- **The check is opt-out, not opt-in.** It also runs quietly from `devp run` and `devp status`, at most once every 7 days, and prints one line only when a newer version exists. Disable it permanently with `devp config set update_check false`. It sends no body, no identifier and no usage data — see [PRIVACY.md](PRIVACY.md).
- **`DEV_PRUNE_OFFLINE=1`** keeps the process off the network entirely — the release check and the extension-download fallback alike — regardless of any setting. For air-gapped machines and test suites; the durable per-user switch remains `devp config set update_check false`.
- **Examples**:
  ```bash
  devp update
  devp update -y
  devp update --install
  devp update --channels
  devp update --offline
  ```

---

### 11. `devp setup [--status]`
- **Description**: Installs whatever dev-prune integration is missing and leaves the rest alone: the `devp` alias, the managed binary directory on your `PATH` (a user `PATH` entry on Windows, `~/.local/bin` symlinks elsewhere — this is what keeps `devp` working after the venv or npx cache it was installed from disappears), the exported skill (`SKILL.md` and its `references/` folder), the skill installed into any detected AI agent skills directory (`~/.claude/skills/dev-prune/`), the file-manager icon registration for `*.devprune.json`, the global Git auto-registration hooks, and the OS scheduler. On Windows, a scheduler that is already installed gets its `devpw.exe` reconciled against the running release in the same pass: the scheduled task runs devpw itself, so nothing devpw does can ever replace devpw, and this pass is the first place freshly upgraded console code runs unattended enough to close that loop (it stands down under `DEV_PRUNE_OFFLINE` and `version_lock`, and only moves an existing, stale twin forward). A scheduler that is already installed is also compared with this release and your settings (interval, program, working directory, description, power settings) and patched in place where it has drifted, keeping the time of day you already have; if the scheduler refuses the update, that is remembered in `scheduler-sync-refused` and the pass does not retry it until `devp daemon install`. The skill is kept current the same way: `setup` and the first command after an upgrade rewrite any copy that is behind this release, repair a file that was changed or deleted, and remove files a newer layout dropped only when devp wrote them and they are unchanged. An older devp never overwrites a newer skill. It also offers [`devp trust --fix-ownership`](#18-devp-trust---json---fix-ownership) when Git refuses to read a registered repository. Safe to run repeatedly — it is the same pass the install scripts run, the same one `devp init` runs, and the same one that runs by itself on the first command after an upgrade. Typing it is also the durable yes to the first-run question: a machine where the setup walkthrough was quit — or never shown — treats `devp setup` as the answer, and upgrades maintain what it installed from then on.
- **`--status`**: Report what is installed, what is not, and which automation settings are in force. Changes nothing.
- **Skips, rather than forces**:
  - Git hooks, when `git` is not on `PATH` (with instructions to install it), or when `core.hooksPath` already belongs to husky, pre-commit or lefthook and `auto_hooks_chain` is off. Take the slot without displacing that tool: `devp hook install --chain`.
  - The alias, when the running process *is* `devp` and the file cannot be replaced under it (Windows).
  - Anything switched off by `auto_setup`, `auto_hooks`, `auto_daemon`, or `DEV_PRUNE_NO_AUTO_SETUP=1`.
- **Editor extension**: when a VS Code-family CLI is on `PATH` — `code`, `code-insiders`, `codium`, `codium-insiders`, `cursor`, `windsurf`, `positron` or `kiro` — and the [dev-prune extension](IDE_INTEGRATION.md) is not installed, one run asks — once ever, only at an interactive terminal, never in CI or containers — whether to install it into each editor found. Each editor installs from its own registry (Marketplace for VS Code, OpenVSX for most forks); if a fork's registry does not carry the extension, the `.vsix` from the newest `vscode-v*` release is installed instead — the extension ships on its own tags, so that is a different release from the one `devp update` tracks. Decline and it never asks again; `code --install-extension VKrishna04.dev-prune` installs it by hand later.
- **Examples**:
  ```bash
  devp setup
  devp setup --status
  DEV_PRUNE_NO_AUTO_SETUP=1 devp init ~/code   # register repositories, install nothing
  ```

See [Background Automation](BACKGROUND_AUTOMATION.md) for the full decision flow.

---

### 12. `devp doctor [PATH] [--fix]`
- **Description**: One read-only pass that answers "why is this not doing what I expect". Without a path it checks the installation; with one it checks that repository and ends by naming the single reason a prune pass would or would not touch it. Plain `doctor` changes nothing — no config is created, no integration installed, no package manager run — and when some of what it found is repairable, its verdict says how many findings `--fix` would mend. Repositories on a drive that is not connected are reported as one `Inactive` note naming the drives; `--fix` does not write into them.
- **Cache size limit note**: without a path, doctor also adds a "Cache size limit" note when the Go build cache or the ccache cache is over `cache_limit_gib`. It is informational: it never adds a warning and never changes the exit code.
- **Without a path** it reports: version, executable location, whether `devp` sits beside it and whether that directory is on `PATH`; **which package manager installed this copy, and the exact commands that upgrade and remove it through that manager** — the installers, cargo, npm, bun, pnpm, yarn, uv, pipx, pip, WinGet, Scoop or Homebrew, never a warning, because an unrecognised location is a valid way to run a binary; **the install receipt**, for a copy one of the install scripts wrote — its version, which of `install.sh` and `install.ps1` wrote it, and the date, read from `<bindir>/install.json` rather than worked out again, and simply absent for every other channel because a date belonging to a different file is worse than no date; **any other copy of dev-prune on the machine that runs a different version** — `PATH` plus every fixed directory those managers install into, searched even when they are not on `PATH`, because a copy nobody can see is a copy nobody upgrades and the one that runs the day `PATH` changes (nothing is deleted: the manager that installed a copy is the only thing that should remove it); **the windowless scheduler binary** (`devpw.exe`, Windows), checked by build stamp against the running version, because the scheduled task runs that file and a stale one silently runs old code every night, with `devp update --install` named as the fix; the config directory and whether `registry.json` parses; **the last scheduled pass**: when it ran, how many repositories it pruned, skipped and failed, and the first few failures by name, read from `last-scheduled-pass.json` and a warning only; **the registered schedule against your settings**, with `--fix` repairing a drifted one; **Git ownership**, a warning naming how many registered repositories Git refuses to read; every stored setting revalidated against the range its own `config set` enforces; `SKILL.md`, file icons, Git hook state, the scheduler and the three `auto_*` settings; the package-manager binaries the registered repositories actually need; the registry's own health (missing paths, unreadable per-repo configs, reclaimable totals); and the release-check state.
- **Duplicate installs**: without a path, doctor also lists every `devp` it finds (the running one, the managed copy and those on `PATH`) with its path and version. More than one distinct version is a warning, never a failure: it names each copy, which one the scheduled task runs, which one the Git hook shims call, and points at `devp installs` for the full list and `devp installs clean` to remove the extras (doctor itself runs nothing). The same version in several places is an info line only. A `registry.json` written by a newer devp than this one is a separate warning; this copy still reads it but will not write it (see [One devp per device](BACKGROUND_AUTOMATION.md#one-devp-per-device)).
- **With a path** (`devp doctor .`) it also says what the last scheduled pass did with that repository, and why, when it skipped it or failed on it.
- **With a path** (`devp doctor .`) it reports: whether it is a Git repository, whether it is registered, any opt-out in force, whether `.devprune.json` parses, what it overrides, and any key in it that dev-prune does not read (a warning, not an error — unknown keys are tolerated so a newer file never bricks an older dev-prune, which makes this the one place a typo'd key is ever pointed out), the effective idle threshold against real activity, the effective size floor and scan depth, then every discovered project with its manager, whether the file that gates it is present, and each bloat directory's size and status.
- **`--fix`** — diagnosis first, then treatment: run the same checks, then repair what they found. It mends *installed-but-broken* only — a stale or missing `devp` twin, a `devpw.exe` scheduler binary behind the running release (its own verified download from GitHub Releases, and the one repair that touches the network: it stands down under `DEV_PRUNE_OFFLINE` and `version_lock`), a missing or outdated skill export or agent-skill copy, a scheduler entry that has drifted from this release or from `check_interval_days`, Git ownership refusals (it shows the list and asks, default No, and without a terminal it only names `devp trust --fix-ownership`), Git hooks or a scheduler entry whose recorded binary no longer exists, a chained hook set that has drifted from the tool it forwards to, and registry entries whose repository is gone (the same cleanup as `devp unlink --missing`). Each repair is the corresponding `devp setup` pass re-run, so a repair can never do more than setup itself would; each re-checks state first, so a finding that healed in the meantime reports "already in place". It never performs a first-time install (that is `devp setup`'s job, gated by your `auto_*` settings), never touches an unreadable `registry.json` (a parse failure is for you to look at, not for a tool to guess at), and with `DEV_PRUNE_NO_AUTO_SETUP=1` set it skips every repair that writes outside the config directory, naming the command to run yourself. Problems `--fix` cannot mend are re-listed as such. Cannot be combined with a `PATH` — repository findings (not a Git repo, opted out, idle) are facts about your project, not breakage to mend.
- **Exit codes**: `0` when everything works, warnings included — a missing scheduler should not fail a script. `1` only for something actually broken: an unreadable `registry.json`, an out-of-range setting, a registered path that no longer exists, a directory that is not a Git repository, or a `devpw.exe` behind the running release *while the scheduler is registered to run it*: that copy runs old code unattended every night, which is breakage, not a nuisance. The same drift on a twin the scheduler does not run is only a warning. `--fix` exits `0` when everything it found was repaired, `1` when any repair failed, was skipped, or was out of its reach.
- **Examples**:
  ```bash
  devp doctor              # the installation
  devp doctor .            # this repository
  devp doctor ~/Code/api
  devp doctor --fix        # repair what the checks found
  ```

---

### 13. `devp skill [--agent <EDITOR> | --detected] [--prompt <KIND>] [--copy] [--rules-file <path>]`
- **Description**: Exports the skill, a short [`SKILL.md`](../.agents/skills/dev-prune/SKILL.md) plus the `references/*.md` files an agent opens on demand, into the config directory, installs it into any detected on-disk agent skills directory (`~/.claude/skills/dev-prune/` — the same install `devp setup` performs automatically), reports which of the editors below this machine or repository shows traces of, and displays ready-to-copy AI Agent onboarding prompts for whichever assistant you use.
- **Versioning**: the skill is versioned with the crate. Each copy carries a `skill-manifest.json` listing the files devp wrote and a SHA-256 for each. When the binary is newer, the copy is rewritten (atomically, so an agent never reads half a file), a file you edited or added yourself is left alone, and a file a newer layout dropped is removed only if it is listed in the manifest and still matches its hash. A copy from a newer devp is never downgraded. A skill installed as a single `SKILL.md` by an older release is migrated on the next command, and `devp doctor --fix` repairs a missing file.
- **The detection report**: an editor counts as detected when its home-directory footprint exists (`~/.cursor`, `~/.continue`, `~/.antigravity-ide`, …), when its extension is installed under a VS Code-family editor's extensions directory (Cline, Roo Code, Kilo Code, Continue, Amazon Q, GitHub Copilot), or when the current repository carries its config directory — evidence the *team* uses it even if this machine never has. Detection is pure `exists()` checks: nothing is executed, nothing is written. Each detected row shows whether this repository's rules are current, stale, or missing, and the exact `--agent` command that writes them.
- **`--detected`**: writes rules for every editor on that report into the current repository in one pass — the batch form of `--agent`. Like `--agent`, it must be run from a repository root, and it conflicts with `--agent`, `--prompt` and `--rules-file` (name one editor or take them all, not both).
- **`--prompt <workspace|agent>`**: prints just that one onboarding prompt on its own, with no header, checkmark or fence, so it can be piped or scripted instead of read from a decorated block. Writes nothing: no `SKILL.md` export, no skill-directory install. Conflicts with `--agent`, `--rules-file` and `--detected`.
- **`--copy`**: sends the `--prompt` output straight to the clipboard (via the platform's clipboard tool, e.g. `clip.exe` on Windows, `pbcopy` on macOS, `wl-copy`/`xclip` on Linux) instead of printing it to stdout; a line on stderr says which tool was used. Requires `--prompt`; using it alone is a usage error.
- **`--rules-file <path>`**: upserts the same marked block the six shared-file `--agent` targets use into any path you name inside the current repository, for an editor not covered by `--agent`, one that renamed the file it reads, or a future tool that doesn't exist yet. `path` must be relative and stay inside the repository (no absolute paths, no `..` segments) and the current directory must be a Git repository root, the same rule `.git`-boundary safety applies everywhere else in dev-prune. Conflicts with `--agent`, `--prompt` and `--detected`.
- **`--agent <EDITOR>`**: instead writes per-repository rules into the current repository (it must be a Git repository root), in the file that editor's agent actually reads:

  | Editor | File written |
  |---|---|
  | `cursor` | `.cursor/rules/dev-prune.mdc` (with Cursor's rule frontmatter) |
  | `windsurf` | `.windsurf/rules/dev-prune.md` |
  | `antigravity` | `.agent/rules/dev-prune.md` (Gemini Antigravity) |
  | `cline` | `.clinerules/dev-prune.md` |
  | `roo` | `.roo/rules/dev-prune.md` (Roo Code) |
  | `kilocode` | `.kilocode/rules/dev-prune.md` (Kilo Code) |
  | `continue` | `.continue/rules/dev-prune.md` (Continue) |
  | `amazon-q` | `.amazonq/rules/dev-prune.md` (Amazon Q Developer) |
  | `kiro` | `.kiro/steering/dev-prune.md` (Kiro) |
  | `trae` | `.trae/rules/dev-prune.md` (Trae) |
  | `junie` | `.junie/guidelines.md` — as a marked block (JetBrains Junie) |
  | `gemini` | `GEMINI.md` — as a marked block (Gemini CLI) |
  | `zed` | `.rules` — as a marked block (Zed reads it ahead of every other convention) |
  | `copilot` | `.github/copilot-instructions.md` — as a marked block |
  | `aider` | `CONVENTIONS.md` — as a marked block. Aider is the one target that does not read its file by finding it: add `read: CONVENTIONS.md` to `.aider.conf.yml`, or start it with `aider --read CONVENTIONS.md`. Writing the file prints that instruction |
  | `agents-md` | `AGENTS.md` — as a marked block; the cross-tool convention Codex, Jules, Amp, OpenCode and others read |

  The six shared files (`agents-md`, `aider`, `copilot`, `gemini`, `junie`, `zed`) are edited inside dev-prune's `<!-- dev-prune:rules:start -->`…`<!-- dev-prune:rules:end -->` markers only: a re-run replaces the block, and every byte outside the markers is left exactly as found. The rules file is inert data and safe to commit if the whole team's agents should have it. Claude Code is deliberately not in the list — its skill installs globally, so there is nothing to write per repository. This table is frozen on purpose: see [`docs/IDE_INTEGRATION.md`](IDE_INTEGRATION.md) for why, and use `--rules-file` for anything not listed.
- **Examples**:
  ```bash
  devp skill
  devp skill --agent cursor
  devp skill --agent agents-md
  devp skill --detected
  devp skill --prompt agent
  devp skill --prompt agent --copy
  devp skill --rules-file .windsurfrules
  ```

---

### 14. `devp uninstall [--deep]`
- **Description**: Removes dev-prune from the machine: the OS daemon scheduler, the global `core.hooksPath` (only if it still points at dev-prune), the installed agent skill, the `PATH` entry (or `~/.local/bin` symlinks), and the binaries themselves — both the managed pair and the copy you invoked. On Windows, where a running executable cannot delete itself, the copy you invoked is *renamed aside* — which Windows does allow — so the command stops resolving the moment this one finishes, and the leftover file is queued for deletion at the next restart. Nothing is left running behind it: dev-prune starts no process that outlives the command, which is deliberate — a program that leaves a shell behind to delete itself is the shape anti-virus heuristics quarantine. Without `--deep` the configuration survives, so a reinstall picks up where you left off. The recorded first-run answer does not survive: uninstalling clears it, so the next install — or the next upgrade of a copy that stays behind — asks before putting any of it back. With `--deep`, also wipes the global configuration folder (`~/.config/dev-prune/`) and every registered repository's `.devprune.json`; `--deep` asks for confirmation, and refuses outright with no terminal to ask on unless `-y` is passed. Exits `1` only if something is still installed *under the name it was installed as* — which is the thing that would keep `devp` resolving. A file that was renamed aside but could not be queued for the restart (queuing writes to `HKLM`, so it needs an elevated shell) is reported with the one `Remove-Item` line that finishes it, and does not fail the uninstall. With `DEV_PRUNE_NO_AUTO_SETUP=1` set, the uninstall is hands-off about the integrations that variable told setup never to install: the scheduler and agent skills are left alone (with a note), and the sweep searches only `PATH` instead of also guessing install directories from the home folder.
- **The stray-copy sweep**: installing from pip, npm, cargo and uv over time leaves copies of `devp` in `~/.cargo/bin`, `~/.local/bin`, npm's global directory and one `Scripts` folder per virtualenv — some on PATH, some not, and any one of them keeps the command resolving after an "uninstall". Both modes therefore end by scanning every directory on your PATH plus the well-known install locations for other copies of `dev-prune`/`devp` (matched by name only; nothing else in those directories is ever touched, and dev builds under a `target/` folder are skipped). What it finds is listed — each copy annotated with the package manager that owns it — and removed after **one confirmation**: `[y/N]` interactively — a bare Enter declines, `--yes` auto-confirms, and with no terminal and no `--yes` the copies are left in place with a note, without failing the uninstall. For each manager-owned copy the manager's own line (`pip uninstall dev-prune`, `npm uninstall -g dev-prune`, `bun remove -g dev-prune`, `pnpm remove -g dev-prune`, `yarn global remove dev-prune`, `cargo uninstall dev-prune`, `uv tool uninstall dev-prune`, `pipx uninstall dev-prune`) is printed at the end so its records get cleared too.
- **Examples**:
  ```bash
  devp uninstall
  devp uninstall --deep
  devp uninstall --deep -y     # non-interactive; also confirms the stray-copy sweep
  ```

---

### 15. `devp stats [--json]`
- **Description**: What dev-prune has actually done for you, as opposed to what it could do next. Lifetime space reclaimed, how much has been emptied out of package-manager caches, how many prune passes there have been, the most recent pass and how to undo it, the last ten passes, the ten repositories that have given back the most, which package managers those reclaims came from, and how many of the passes you typed yourself. Read-only — it touches the registry and the prune log, and nothing else.
- **Three space figures, not one**: `Space reclaimed` is what pruning gave back, `Caches emptied` is what [`devp caches clear <manager>`](#devp-caches-clear-manager---over-cap---unused---dry-run---yes---json) gave back, and `Containers cleared` is what [`devp caches clear <engine>`](#devp-caches-clear-engine---dry-run---yes---json) gave back. They are never added together, because they do not cost the same to undo: one reinstall in one repository, a download in every project on the machine, and a pull of the whole layer stack. `Caches emptied` counts from **1.9.0** and `Containers cleared` from **1.17.0**; a machine that did either before upgrading starts that figure at zero.
- **`By package manager`**: which of the thirty-eight adapters is actually earning its keep, ranked by lifetime bytes with the directory count beside it. Pruning only — emptying a cache is not a prune pass and never enters the log this is summed from, so the figures here do not add up to `Caches emptied` or to the lifetime total above, and the section says so under itself rather than letting the arithmetic look broken.
- **`How passes start`**: the same bytes split by what started the pass — `manual`, `scheduled` or `dashboard` — with each one's share. All three print even at zero, because a `scheduled` line reading zero passes is the answer to "is the daemon doing anything", and a section that hid its empty rows would delete exactly that answer. When it does read zero, the report points at `devp status daemon`.
- **Why it is separate from `status`**: [`devp status`](#6-devp-status---top-n---drift---json) answers "what can I reclaim right now". Folding a history report into it would put a screen of the past above the list people open it for.
- **When a number here raises a question**, [`devp history`](#20-devp-history---pass-n---limit-n---all---scores---json---export-path) answers it: this report says ten passes freed 27 GiB, that one says which pass, started by what, and every directory it took.
- **A note on upgraded machines**: the lifetime total has been accumulating since 1.0.0, but the per-repository figures and the pass history are only recorded from **1.1.0** onward, and the two breakdowns from **1.17.0** — they read the prune log, which did not exist before it. A machine that pruned for months before upgrading will show a large lifetime total next to an empty "Biggest reclaims" section, and each section says how much it could not account for rather than implying nothing ever happened.
- **Flags**:
  - `--json` — emit one machine-readable document instead of the report.
- **Examples**:
  ```bash
  devp stats
  devp stats --json | jq '.lifetime.bytes_freed'
  devp stats --json | jq '.lifetime.cache_bytes_freed'

  # The manager that has given back the most
  devp stats --json | jq -r '.by_manager.managers[0].manager'

  # How many passes ran unattended
  devp stats --json | jq '.by_trigger.triggers[] | select(.trigger == "scheduled") | .passes'
  ```

---

### 16. `devp completions <SHELL>`
- **Description**: Prints a shell completion script to stdout. `<SHELL>` is one of `bash`, `zsh`, `fish`, `powershell` or `elvish`. The script is generated from the same argument definition the binary parses with, so a flag cannot exist in one and be missing from the other.
- **Output**: the script and nothing else — no banner, no header, no credit line. The output is meant to be redirected to a file or `eval`'d, and anything extra in it is a shell error on every new terminal.
- **Which name gets completed**: whichever one you invoked. `devp completions bash` completes `devp`; `dev-prune completions bash` completes `dev-prune`. They are the same executable, but a completion script is registered against a command *name*, so generate one for each name you actually type.
- **Examples**:

  ```bash
  # Bash — current shell, then permanently
  source <(devp completions bash)
  devp completions bash > ~/.local/share/bash-completion/completions/devp

  # Zsh (a directory already on $fpath)
  devp completions zsh > ~/.zfunc/_devp

  # Fish
  devp completions fish > ~/.config/fish/completions/devp.fish
  ```

  ```powershell
  # PowerShell — append to your profile so it loads in every session
  devp completions powershell | Out-File -Append -Encoding utf8 $PROFILE
  ```

---

### 17. `devp man [COMMAND] [--dir <DIR>] [--roff]`
- **Description**: The manual, generated from the same clap definitions `--help` prints — so the manual cannot describe a flag the program does not have.
- **At a terminal, `devp man` prints the contents page**: every command grouped by what it is for with one line each, the flags that go *before* the command, and the exit codes. It is a page to navigate from, not a page to read straight through — which is why it is not the top-level `--help` text, one screen of prose followed by every subcommand's one-liner in definition order.
- **`devp man <command>`** prints that one command's page. It is the same text `devp <command> --help` prints, because it is the same definition; the name that is easier to remember is the point.
- **Roff appears only where something can use it.** `man` formats roff and people do not read it, and on Windows there is no `man` to hand it to — so a terminal gets readable text, and a redirect or a pipe gets roff: `devp man > devp.1` and `devp man | man -l -` are unchanged, as is `devp man run --roff > devp-run.1`. `--roff` forces roff at a terminal too.
- **Flags**:
  - `--dir <DIR>` — write the full set into a directory instead: `devp.1`, `dev-prune.1` (the same page under the binary's other name) and one `devp-<command>.1` per subcommand, ready to copy onto `manpath`.
  - `--roff` — print roff even at a terminal.
- **Exit code**: `0`, or `1` when `COMMAND` is not a command — the error lists the ones that are.
- **Examples**:
  ```bash
  devp man                        # the contents page, on any platform
  devp man run                    # one command's page
  devp man | man -l -             # read it formatted by man (Linux/macOS)
  devp man --roff > devp.1        # save the roff source
  devp man --dir ./man            # write the full set into ./man
  sudo cp man/*.1 /usr/local/share/man/man1/
  ```

---

### 18. `devp trust [--json] [--fix-ownership]`
- **Description**: What dev-prune is allowed to do on this machine, on one screen. Read-only — it reads the registry and the OS and changes nothing. The one exception is `--fix-ownership`, which is a repair and says so before it does anything.
- **Three sections, and the split is the point**:
  - **Guaranteed by the code** — the seven [safety invariants](SAFETY_INVARIANTS.md) plus the two questions asked as often as any of them: there is no telemetry endpoint, and build output is never deleted. These rows read the same on every machine. None of them has a setting or a flag behind it, and a build where one did not hold would be a bug, not a configuration.
  - **On this machine** — read live: whether the scheduler is installed, whether the Git hooks register repositories on their own, how many repositories are registered, the idle window, the managed binary's path, and the settings that widen what may happen without you asking.
  - **Binaries on this machine** — **every** copy of `dev-prune`, `devp` and `devpw` on this machine, not only the managed ones: everything on `PATH`, plus the install directory of every channel dev-prune knows about, whether or not that directory is still on `PATH`. The one currently running is marked and listed first. Each row carries the version it was built as, the package manager that put it there, its SHA-256 and a VirusTotal lookup URL for that digest. The version is read out of the file rather than by running it, so it is blank for anything built before 1.17.0; the newest copy is marked `(latest release)` when a release check has confirmed that is the newest release, and `(newest here)` when it is only the highest version on this machine. This exists because an antivirus judges the bytes on your disk, not the asset on a release page, so the only digest worth showing you is your own — and on a machine that has both a `cargo install` and an installer run, "your own" is several files of different ages. The links are lookups by hash: the digest is computed locally, the URL is printed rather than fetched, and no file is uploaded anywhere. A digest the service has never seen returns *not found*, which means unscanned — not clean. On Windows `dev-prune.exe` and `devp.exe` as shipped are one file under two names and share a digest on purpose; `devpw.exe`, the console-free build the scheduler runs, is a separate `[[bin]]` target and legitimately differs. A copy installed from a release matches the `.sha256` published beside the asset and the per-file `.zip.contents.sha256` manifest; one built by `cargo install` was compiled locally and matches nothing published. Shims are not listed — npm's `.cmd` and `.ps1` wrappers are text files that run the real executable, and a digest for one would compare against nothing. Nothing found is ever executed, only hashed. More than one copy is not a fault; [`devp uninstall`](#14-devp-uninstall---deep) lists them with the command that removes each.
- **The three settings that widen anything** are named individually rather than summed into a grade: `require_confirmation` set to `false`, `allow_manifest_rewrite`, and any [opt-in adapter](#5-devp-run-target_path) (`enable_cargo`, `enable_gradle`, `enable_maven`, `enable_swift`, `enable_dart`, `enable_mix_build`, `enable_vcpkg`, `enable_cmake_build`, `enable_dotnet_build`, `enable_godot`, `enable_unity`, `enable_unreal`, `enable_defold`, `enable_cocos`, `enable_zig`, `enable_stack`, `enable_cabal`, `enable_sbt`, `enable_nx_turbo`, `enable_platformio`) — the only ones that make a *build tree* deletable. Each was switched on deliberately; [`devp config show`](#8-devp-config-action) has all of them and `devp config set <key> <value>` puts one back.
- **No letter grade, on purpose**: `trust level: MEDIUM` tells nobody which switch to look at. The report lists the switches.
- **Row marks**: `+` guaranteed or safe, `!` widened, blank for a neutral fact (a path, a count).
- **Flags**:
  - `--json` — emit one machine-readable document instead of the table.
  - `--fix-ownership` — add every registered repository Git currently refuses to read to your global `safe.directory` list. Git's *"detected dubious ownership"* refusal fires when the account that owns a working tree on disk is not the account running Git — routine after a Windows reinstall, a restored backup, or a drive moved between machines. It matters here because dev-prune dates a repository by its last commit: one Git will not read has no known age, so it is never pruned and `devp run` reports it as unexaminable. The repair prints the full list first and asks (default No); it only ever adds a single registered folder that exists on the drive it was registered on, never `*` or a folder ending in `/*`. The same question is put at the places the refusal is noticed: an interactive `devp run`, `devp setup` and `devp doctor --fix`. It is never put to `--json`, `--yes`, `--daemon` or `--dry-run`, without a terminal, or in CI. Paths are written with forward slashes, the only spelling Git compares against even on Windows, and a path already in the list is not added twice. Cannot be combined with `--json`.
  - `--yes` — answer yes to that confirmation. Only valid with `--fix-ownership`.
- **Exit code**: always `0`. A widened setting is a choice, not a failure — use [`devp doctor`](#12-devp-doctor-path---fix) for something that exits non-zero on breakage.
- **Examples**:
  ```bash
  devp trust
  devp trust --fix-ownership          # shows the list, then asks
  devp trust --fix-ownership --yes    # for a script
  devp trust --json | jq '.summary.widened'
  devp trust --json | jq -e '.summary.widened_count == 0'   # non-zero if anything is widened
  devp trust --json | jq -r '.binaries[] | "\(.sha256)  \(.name)"'   # compare against the release manifest
  devp trust --json | jq -r '.binaries[] | "\(.channel)\t\(.path)"'   # which manager put each copy there
  ```

---

### 19. `devp install [--channel <NAME>] [--dry-run]`
- **Description**: Move this installation from one package manager to another.
- **Off the front page since 1.17.0**: it no longer appears in `devp --help` or in shell
  completions, because the name reads like "install the tool" and what it does is move
  an existing installation. It works exactly as before and stays documented here and in
  `devp man install`; the honest fix is a rename, which waits for 2.x. [`devp update`](#10-devp-update---offline----install----channels) always upgrades the copy that is running, through whichever channel installed it; this command changes *which* channel owns it. With no `--channel` it reports the channel that owns the running binary and lists the names `--channel` accepts.
- **The order is the safety property**: it installs through the manager you name first, then removes the old copy through the manager that put it there. An install that fails leaves the working copy exactly where it was, so there is no window in which the machine has no `devp`.
- **On Windows the old manager's command is printed, not run.** Windows will not let a package manager delete a binary that is executing, and no ordering inside one process changes that: `cargo uninstall` fails with `Access is denied` and *keeps* its ledger entry. Exit first, uninstall second, is the only order that clears the record, so the command is handed to you — one line to paste in a new shell — rather than run invisibly after this one exits. On Linux and macOS it is simply run, because there a manager can remove a binary that is running.
- **Why it uninstalls through the old manager rather than deleting the file**: cargo, npm, uv, pipx and the rest each keep a record of what they installed. A manager whose record still says `dev-prune` is present will put the old binary back on its next upgrade, and two copies on `PATH` means which one wins is an accident of ordering.
- **Nothing is migrated, because nothing needs to be.** Settings, the repository registry and the undo history live in the config directory, which no package manager owns and none of them touch.
- **The receipt**: when the running copy is the one an install script put there, plain `devp install` prints a `Receipt:` line as well — its version, which script wrote it, and when. `install.sh` and `install.ps1` each write `install.json` beside the binary as their last step, and `devp uninstall` removes it along with the binary it describes:
  ```json
  {
    "schema": 1,
    "version": "1.25.0",
    "channel": "installer",
    "installed_by": "install.sh",
    "installed_at": "2026-08-25T09:14:02Z",
    "exe": "/home/you/.config/dev-prune/bin/dev-prune",
    "alias": true,
    "path_entry": true
  }
  ```
  It exists because the two scripts and the binary each used to work the same facts out independently, and three derivations of one truth is how they drift; it also outlives the shell that ran the one-liner, which no variable inside the script does. It is a record and never a setting: nothing reads it to decide anything, `--channel` still classifies the running copy by where its file is — no receipt can describe a copy that arrived through `cargo install` — and a missing file means "no installer of ours wrote one" rather than an error. `alias` records whether `devp` was installed beside `dev-prune`; `path_entry` whether the directory is on `PATH` because one of the scripts put it there.
- **Channel names**: `installer`, `cargo`, `npm`, `bun`, `pnpm`, `yarn`, `uv`, `pipx`, `winget`, `scoop`, `homebrew`. `cargo` uses `cargo binstall` when it is available and `cargo install` otherwise; `yarn` means Yarn 1.x, the only Yarn with `yarn global`; `uv` installs `dev-prune@latest`, because `uv tool install dev-prune` against an environment uv already has reports "already installed" and exits successfully having changed nothing; `scoop` and `homebrew` add the project's bucket or tap first, best-effort, because re-adding one that is already there fails harmlessly. A bare `pip install` is not offered as a destination: it puts the console script wherever the active interpreter happens to be, which is the ambiguity `uv tool` and `pipx` exist to remove.
- **Flags**:
  - `--channel <NAME>` — the manager to move to. Omit to report the current one.
  - `--dry-run` — print the numbered plan and run none of it.
  - `--yes` (global) — skip the confirmation prompt.
- **Two cases have nothing to uninstall**, and the plan says which: a copy installed by the install script (the managed copy stays and refreshes itself from the new binary), and a copy in an unrecognised location (remove the file yourself if you want it gone).
- **Exit code**: `0` on success or a clean `--dry-run`, `1` if the install through the new manager fails. A failed *uninstall* of the old copy warns and still exits `0` — the new copy is installed, and the command to finish the job is printed.
- **Examples**:
  ```bash
  devp install                              # which channel owns this copy
  devp install --channel winget --dry-run   # print the plan, change nothing
  devp install --channel uv                 # move onto uv, and remove the old copy
  devp install --channel cargo --yes        # skip the confirmation prompt
  ```

---

### 20. `devp history [--pass N] [--limit N] [--all] [--scores] [--json] [--export [PATH]]`
- **Description**: Which pass deleted what, and what asked it to. [`devp stats`](#15-devp-stats---json) says a number of passes freed a number of bytes; this says that pass #2 ran at 09:14 as `devp run --daemon`, took 4.02 GiB out of two repositories, and names all three directories. Read-only — it never deletes anything and never puts anything back.
- **Two levels, on purpose**: bare `devp history` is one line per pass, because twenty passes across a workspace is thousands of directories and nobody scrolls that. `--pass N` opens one of them in full, grouped by repository, biggest repository first.
- **What is recorded per pass**: when it ran, what started it, the exact command line, the version of dev-prune that ran it, and every directory removed with its repository, its package manager and its size.
- **What started it** is one of three, and there are only three: `manual` (you typed [`devp run`](#5-devp-run-target_path)), `scheduled` (the background pass, `devp run --daemon`), and `dashboard` (the `[p]` key inside [`devp status`](#6-devp-status---top-n---drift---json)). A Git hook is not on the list because a hook runs [`devp link`](#2-devp-link-path) and deletes nothing.
- **Where it is kept**: `prune-log.jsonl` beside the registry, one JSON object per line, holding the **100** most recent passes. It is separate from `registry.json` because every command loads the registry and rewrites it whole; only this command reads the log. Nothing depends on it — deleting the file loses the report and nothing else, and [`devp restore --last-run`](#9-devp-restore-path---last-run) still works, because it reads the registry.
- **On an upgraded machine**: per-directory detail is recorded from **1.17.0** onward. Passes older than that still appear, with their totals, marked `(totals only)` — the numbers were always in the registry, and a report that showed nothing next to a `devp stats` reading "10 prune passes" would look like a bug rather than a gap.
- **When the output is long**: the directory list of one pass is capped at 200 entries **when it is going to a terminal**, and says how many were left out. Redirect it or pipe it and nothing is elided. `--export` writes the whole thing regardless.
- **Flags**:
  - `--pass N` — one pass in full. `1` is the most recent, matching the numbers in the list. A number nobody has is a usage error (exit `2`), including under `--json`, so a script cannot read an empty result as "that pass deleted nothing".
  - `--limit N` — how many passes to list. The default is the 20 most recent.
  - `--all` — list every pass the log holds.
  - `--scores` — the all-time records instead of the list: the three largest single-repository cleanups and the three largest whole passes, each with when it happened and what it reclaimed, read from the same log. [`devp scores`](#21-devp-scores---json) is the same command under a shorter name. Conflicts with `--pass` and `--export` (exit `2`), because a record book is not a pass to open or a log to file away.
  - `--json` — emit the whole log as one document instead of the report. Combines with `--pass N` to emit just that one, or with `--scores` to emit the records as their own document (`"command": "history --scores"`).
  - `--export [PATH]` — write the JSON document to a file. With a path, exactly that path; with a directory, a generated filename inside it; bare, `dev-prune-history-<date>.json` in your documents folder (`~` if there is no documents folder). Combines with `--pass N` to export one pass.
- **Exit codes**: `0` on success, including when nothing has ever been pruned. `2` for a pass number that does not exist. `1` if the export cannot be written.
- **Examples**:
  ```bash
  devp history                          # the last 20 passes, one line each
  devp history --pass 1                 # what the most recent pass deleted
  devp history --scores                 # leaderboard of largest cleanups
  devp history --all > passes.txt       # every pass, nothing elided
  devp history --export                 # a JSON file in your documents folder
  devp history --export ~/passes.json   # or exactly where you say
  devp history --json | jq '[.passes[] | select(.trigger == "scheduled")] | length'
  ```

---

### 21. `devp scores [--json]`
- **Description**: The record book. The all-time three largest single-repository cleanups and three largest whole passes, each with when it happened and how much came back, with medals on the podium places. It is exactly [`devp history --scores`](#20-devp-history---pass-n---limit-n---all---scores---json---export-path) under a shorter name (same pass log, same output), and like everything under `history` it is read-only.
- **Exit codes**: `0` on success, including when nothing has ever been pruned: an empty record book is still a record book.
- **Examples**:
  ```bash
  devp scores                           # the records, medals and all
  devp scores --json                    # the same records as one JSON document
  ```

---

### 22. `devp installs [--json]` / `devp installs clean [--keep <PATH>]`
- **Description**: Lists every devp on this machine, on `PATH` or not, with its version, how it was installed (the install script, cargo, npm, Homebrew and so on), whether and where it sits on `PATH`, and who uses it: the copy a new shell runs, the copy the scheduler calls and the copy the Git hooks call. Read-only: it never takes the run lock and changes nothing. Under the table, one plain sentence appears when something is off: copies at different versions, a scheduler or Git hook that runs a different copy than your shell, or one copy hiding another on `PATH`. A manager that links both names (cargo's `dev-prune` and `devp`) counts as one install.
- **What it can find**: every `PATH` folder, plus the folders the install script, cargo, Homebrew, Scoop, WinGet, npm, pnpm, yarn, bun, pip, pipx and uv install into, plus `~/bin`, whether or not those are on `PATH`. A copy placed by hand in any other folder that is on no `PATH` cannot be found, and the output says so. It looks at this machine only: not WSL, not containers, not other computers.
- **`--json`**: one document, described under [`devp installs --json`](#devp-installs---json).
- **Exit codes**: `0` unless the search itself broke.
- **`devp installs clean`**: leaves one devp on the machine. The copy that stays is the highest version, ties going to the copy the scheduler runs and then to the first on `PATH`; `--keep <PATH>` names a different one, using a path `devp installs` shows (anything else is a usage error). For every other copy it shows the path, version, channel and the exact command, then asks `[y/N]`; nothing runs without a yes. The commands are each package manager's own: `cargo uninstall dev-prune`, `brew uninstall dev-prune`, `npm uninstall -g dev-prune`, `bun remove -g dev-prune`, `pnpm remove -g dev-prune`, `yarn global remove dev-prune`, `pip uninstall -y dev-prune`, `pipx uninstall dev-prune`, `uv tool uninstall dev-prune`, `winget uninstall --id VKrishna04.dev-prune`, `scoop uninstall dev-prune`. devp never deletes a file a package manager owns. When two copies share one manager, the command cannot be aimed at one of them, so that copy is described and left for you.
  - The install script's own copy has no manager, so it is removed with the same code `devp uninstall` uses, for its binary, aliases and `PATH` entry only. The kept copy's registry, config, scheduler and Git hooks are not touched.
  - A copy no manager claims, or one installed through a tool devp cannot drive, is described with how to remove it and never deleted.
  - A manager that is missing, asks for administrator rights, times out (five minutes) or fails is reported and counted as not removed, and the rest carry on. A manager that exits successfully while the file is still there is reported as a failure. devp never asks for administrator rights.
  - When a removed copy was the one the scheduler or Git hooks called, they are pointed at the kept copy. That works when the kept copy is the one you are running; otherwise the command to run from it (`<kept> setup`) is printed.
  - The copy running the command is never removed, and neither is the kept one. To remove the running copy, run `devp installs clean` from the copy you keep.
  - Refuses (exit `2`) with no terminal to ask on unless `--yes` is passed; `--dry-run` prints the plan, asks nothing and runs nothing. It has no `--json` form. Exits `1` only when a step you confirmed did not complete.
- **Examples**:
  ```bash
  devp installs
  devp installs --json | jq -r '.installs[].path'
  devp installs clean --dry-run
  devp installs clean
  devp installs clean --keep ~/.cargo/bin/devp
  ```

---

## 🔍 Rich Environment Audit (`devp -V` / `devp --version`)

Executing `devp -V` prints detailed diagnostic information:
```
 ___    _____ __     __    ____  ____  _   _ _   _ _____ 
|  _ \ | ____|\ \   / /   |  _ \|  _ \| | | | \ | | ____|
| | | ||  _|   \ \ / /    | |_) | |_) | | | |  \| |  _|  
| |_| || |___   \ V /     |  __/|  _ <| |_| | |\  | |___ 
|____/ |_____|   \_/      |_|   |_| \_\\___/|_| \_|_____|
                                                  v1.25.0 · install script
Every dependency directory on this machine, in one command.
Only what a lockfile can rebuild, and `devp restore --last-run` puts it back.

dev-prune (devp) v1.25.0
  Binary Aliases:  dev-prune | devp
  Author:          VKrishna04
  Repository:      https://github.com/Life-Experimentalist/dev-prune
  Homepage:        https://devprune.vkrishna04.me
  Target OS:       windows
  Architecture:    x86_64
  Compiler:        Rust 1.88+ (edition 2024)
  License:         Apache-2.0

  Config Path:     C:\Users\username\AppData\Roaming\dev-prune\registry.json
  Binary Dir:      C:\Users\username\AppData\Roaming\dev-prune\bin
  PATH Audit:      ✓ Executable directory is active in system PATH.
```

The author and repository are printed so that a stray copy of the binary — downloaded
once, moved to a server, forgotten — can still say where it came from. Both are plain
constants in [`src/constants.rs`](../src/constants.rs); nothing in the code checks them.

The word after the version is the install channel, and it is printed beside every banner —
`devp -V`, `devp init`, `devp run` and `devp status`. It is read from the path of the
running executable, so it costs nothing and works whether or not the manager it names is
still installed:

| Badge | What it means |
|---|---|
| `install script` | `install.sh` / `install.ps1` put it in `<config>/bin`. |
| `cargo`, `npm`, `bun`, `pnpm`, `yarn`, `uv`, `pipx`, `pip`, `WinGet`, `Scoop`, `Homebrew` | That manager owns the file, and `devp update` will ask it to do the upgrade. |
| `standalone` | Nothing on this machine claims the file — an executable downloaded from the releases page, a `target/debug` build, a copy moved by hand. `devp update` has no manager to call and offers `devp update --install` instead, which replaces the file in place. |
| a manager's name that is none of the above | Something owns the file that dev-prune can name but cannot drive — Nix, Volta, mise, asdf, a distribution package. dev-prune will not touch it; ask that manager. |

`devp update --channels` prints the upgrade command for every channel and marks the row
this copy is on.
