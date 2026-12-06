# Configuration

Open this for any config key, per-repository file, or declared directory.

**Global** (`devp config get|set|show`), in `%APPDATA%\dev-prune` on Windows,
`~/Library/Application Support/dev-prune` on macOS, `$XDG_CONFIG_HOME/dev-prune` on Linux:

**The language this is all in**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `language` | `en` | Catalogue for dev-prune's own headings and summary lines: `en`, `zh`, `hi`, `te`, `ta`, `kn`, `ml`, `bn`, `mr`, `gu`, `pa`, `sa`. **Never translate a value you read out of `--json`, a key you pass to `config set`, a flag name or an adapter name**, those are English in every catalogue by design. `DEV_PRUNE_LANG` overrides it for one command; an untranslated key falls back to English |
| `recommendations` | `true` | Whether `devp run --dry-run` ends with the `Detected, but switched off` section (and the `--json` `recommendations` key) naming opt-in adapters that would have found something. Presentation only: changes nothing about what is scanned or deleted. When the user says the hint is noise, `devp config set recommendations false` |

**What gets pruned**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `idle_days` | `15` | Days untouched before a repository is a candidate |
| `min_size_mb` | `0` | Smallest bloat directory worth deleting, in MiB; `0` means no floor |
| `scan_depth` | `6` | How many directory levels below a repository root discovery descends; `config set` accepts `1`-`32` |
| `disabled_adapters` | *(none)* | Adapters to leave alone entirely, comma-separated by name. A disabled adapter is not detected, not counted, not pruned, as if that ecosystem were not installed. `-` clears the list |
| `adapter_idle_days` | *(none)* | Per-adapter idle windows, as `cargo=90,npm=30`. A floor, never a bypass: `max(idle_days, build_idle_days, this)`. `-` clears it |
| `auto_follow_drives` | `true` | Whether a drive that returns at another place (new letter or mount point) is recognised by its volume identity and its entries re-pointed with their history. Off, they stay inactive. A path that now belongs to a different volume is never pruned either way |

**Before anything is deleted**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `require_confirmation` | `true` | Whether a prune pass asks before deleting |
| `allow_manifest_rewrite` | `false` | Whether a pass may run the *writing* sync form that repairs a drifted or missing lockfile |
| `command_timeout_secs` | `600` | Ceiling on any one package-manager command dev-prune runs: the lockfile check before a delete, and the reinstall `devp restore` performs. Nothing is compiled under it, the opt-in build adapters run no command at all during a prune, except a restore whose install builds a native module. The limit is per command, not per run, and scans have no overall limit: only a single `git` call that stops answering is cut off, after 120 seconds, and that repository is skipped for the pass |

**Build trees, every one off by default**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `enable_cargo` | `false` | Turn the opt-in Cargo adapter on (`target/` is compiler output, it comes back by recompiling, not downloading) |
| `enable_gradle` | `false` | Turn the opt-in Gradle adapter on |
| `enable_maven` | `false` | Turn the opt-in Maven adapter on |
| `enable_swift` | `false` | Turn the opt-in Swift Package Manager adapter on |
| `enable_dart` | `false` | Turn the opt-in Dart/Flutter adapter on |
| `enable_mix_build` | `false` | Turn the opt-in **Elixir** Mix build-tree adapter on. Mix is Elixir's build tool; `_build/` is where it puts the compiled project and every compiled dependency, so it comes back by recompiling. Distinct from the always-on `mix` adapter, which claims only the downloaded `deps/` beside it |
| `enable_vcpkg` | `false` | Turn the opt-in vcpkg adapter on (`vcpkg_installed/` holds ports vcpkg built from source, it comes back by recompiling) |
| `enable_cmake_build` | `false` | Turn the opt-in CMake adapter on (claims only a tree holding a `CMakeCache.txt` that names a source directory inside the same repository, a `build/` you made by hand is never touched) |
| `enable_dotnet_build` | `false` | Turn the opt-in .NET adapter on (`bin/` and `obj/`, claimed only when NuGet's `obj/project.assets.json` records this directory's own project file, a `bin/` holding anything of yours is never touched) |
| `enable_godot` | `false` | Turn the opt-in Godot adapter on (`.godot/`, and `.import/` on Godot 3, hold the editor's imported-resource cache; the editor rebuilds it from your assets the next time it opens the project) |
| `enable_unity` | `false` | Turn the opt-in Unity adapter on (`Library/` and `Temp/` hold the editor's import cache, claimed only beside a `ProjectSettings/ProjectVersion.txt`; refused while `Temp/UnityLockfile` says the editor is open; the editor re-imports on next open) |
| `enable_unreal` | `false` | Turn the opt-in Unreal adapter on (`DerivedDataCache/` and `Intermediate/` beside a `.uproject`; never `Saved/`, `Binaries/` or `Content/`; the editor rebuilds the DDC on next open) |
| `enable_defold` | `false` | Turn the opt-in Defold adapter on (`build/` beside a `game.project`; the next build regenerates it; `.internal/` and `assets/` are never claimed) |
| `enable_cocos` | `false` | Turn the opt-in Cocos Creator adapter on (`library/` and `temp/`, claimed only when `package.json` names Cocos Creator; exported `build/` output is never claimed) |
| `enable_zig` | `false` | Turn the opt-in Zig adapter on (`.zig-cache/`, `zig-cache/` and `zig-out/` beside a `build.zig` that declares a `pub fn build`; the next `zig build` puts all three back) |
| `enable_stack` | `false` | Turn the opt-in Haskell Stack adapter on (`.stack-work/` beside a `stack.yaml` that names its `resolver:` or `snapshot:`; the pinned snapshot makes the rebuild reproducible) |
| `enable_cabal` | `false` | Turn the opt-in Haskell Cabal adapter on (`dist-newstyle/` beside a `cabal.project` that declares its `packages`; a lone `*.cabal` file is never claimed) |
| `enable_sbt` | `false` | Turn the opt-in sbt adapter on (`target/` and `project/target/` beside a `build.sbt` that carries a setting, or whose `project/build.properties` pins `sbt.version`) |
| `enable_nx_turbo` | `false` | Turn the opt-in Nx and Turborepo adapter on (`.nx/cache` and `.nx/workspace-data` beside a git-tracked `nx.json`, `.turbo/cache` beside a git-tracked `turbo.json` or `turbo.jsonc`, with a JavaScript lockfile beside the config file; the next `nx` or `turbo run` recomputes them) |
| `enable_platformio` | `false` | Turn the opt-in PlatformIO adapter on (`.pio/build/` beside a Git-tracked `platformio.ini`, plus `.pio/libdeps/` when it declares `lib_deps`; never `.pio/` as a whole) |
| `build_idle_days` | `45` | Extra idle gate for the build-tool adapters (cargo, gradle, maven, swift, dart, mix_build, vcpkg, cmake_build, dotnet_build, godot, unity, unreal, defold, cocos, zig, stack, cabal, sbt, nx_turbo, platformio); applied as `max(build_idle_days, idle_days)` |

**Shared download caches**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `cache_max_gb` | *(none)* | Per-manager cache size caps in GiB, as `default=10,npm=4`. Keyed by cache-manager name (`npm`, `pnpm`, `uv`, `pip`, `cargo`, `go`, `nuget`, …), not adapter name, plus `default` for every manager not named separately. Marks an over-cap manager in `devp caches`; only `devp caches clear --over-cap` acts on it. `-` clears it |
| `cache_auto_trim` | `false` | When true, the scheduled pass (and a confirmed `devp run`) empties the Go build cache or the ccache cache if it is over `cache_limit_gib`. No other cache is touched |
| `cache_limit_gib` | `20` | Whole GiB (at least 1) above which one of those two caches is trimmed. Per cache. `devp caches` marks any cache over it either way |

**Running without being asked**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `auto_setup` | `true` | Whether the integration pass may run unattended. A fresh machine is also asked once, before anything installs; `devp setup` records the yes |
| `auto_config` | `false` | Whether `link`/`init` write a default `.devprune.json` into repositories they register |
| `auto_daemon` | `true` | Whether that pass may register the OS scheduler |
| `auto_discover` | `true` | Whether the scheduled background pass (`devp run --daemon`) looks for unregistered repositories by itself, using the same roots as `devp init --auto`, and registers what it finds. A manual `devp run` never does. Registering is not pruning, a discovered repository still waits for `idle_days` and still needs a lockfile to prove every candidate directory rebuildable, and a repository holding an `ignore.devprune.json` is never registered. `devp config set auto_discover false` turns it off |
| `check_interval_days` | `2` | How often the OS scheduler runs. Saving it updates the registered schedule too, and `devp setup` or `devp doctor --fix` repair an entry that drifted |
| `auto_hooks` | `true` | Whether that pass may install global Git hooks |
| `auto_hooks_chain` | `false` | Whether unattended setup may take a `core.hooksPath` another tool holds, forwarding every hook on to it. Off by default: that setting is one slot, global to the machine, and taking it rewires husky, pre-commit or lefthook for every repository the user has |

**Keeping dev-prune current**

| Key | Default | Meaning |
| :--- | :---: | :--- |
| `update_check` | `true` | Whether to ask GitHub for the latest release. Sends nothing but the request itself |
| `update_check_interval_days` | `7` | Days between automatic release checks; `devp update` always asks |
| `update_check_timeout_secs` | `5` | How long the release check waits for GitHub before giving up |
| `auto_update` | `true` | Download and install a newer release by itself at the end of a prune pass, once the release check has found one. Never runs a package manager unattended, and does nothing on WinGet/Scoop/Homebrew, where the manager owns the upgrade; a failed upgrade warns and never fails the pass |
| `version_lock` | `false` | Pin this copy to the version it is. Outranks everything above: `auto_update` does not run however it is set, `devp update --install` and `devp install --channel` refuse, and the install scripts leave the binary alone. No flag bypasses it; `devp config set version_lock false` is the only way back |


**Per repository:**
- `ignore.devprune.json` in the root, instant skip, checked before anything is parsed.
  It is honoured at registration too: a bulk scan (`devp init`, with or without `--auto`,
  and the daemon's own discovery) will not register a repository that holds it, so a
  repository can decline before it ever appears in `devp status`. `devp link <path>`
  still registers it, because naming one repository is not a bulk scan.
- `.devprune.json`, `"project_name"`, `"ignore": true`, `"override_idle_days": 30`,
  `"min_size_mb": 100`, `"scan_depth": 10`, `"disable_daemon": true` (excluded from
  scheduled passes only), `"disable_hooks": true` (not auto-registered by the global
  hook). Inert data only. Written into `.git/info/exclude`, so it never reaches a commit.
- `project.devprune.json`, the same keys, the same schema, and committed. Created by
  `devp config project . --team`, and deliberately not excluded.

Where both exist, **every key the project file names wins; the personal file answers every
key it does not.** That is the inverse of the usual local-overrides-shared convention and
is deliberate: these are decisions a project makes, and "this repository is not worth
pruning" should survive a colleague's stale local file. "Names a key" means the key is
literally in the file, a project file that never mentions `ignore` does not un-ignore
anything, which is why `--team` creates it holding only its `$schema` line.

**Declared directories.** Either file may also carry a `prunable` section:

```json
{ "prunable": { "directories": [
  { "path": "tools/vendor", "rebuild": "make vendor", "why": "regenerated from tools/manifest.toml" }
] } }
```

That is how a repository names a tree no adapter can recognise. `rebuild` is required; if
nothing has to rebuild the directory, write `"rebuild": "echo not needed"`, which works on
every platform. dev-prune prints the command and never runs it. The directory must also
be git-ignored and untracked, or it is refused; add it to `.gitignore` first. Start the command with
the tool itself, `npm --prefix docs run build`, never `cd docs && npm run build`: the
first word is checked against the machine, and a shell builtin like `cd` is refused
everywhere. These are pruned by the
ordinary pass under the adapter name `declared`, so they obey `--dry-run`, `--min-size`,
`--only` and the schedule. This is the one section where the two files' lists **add up**
rather than one winning.

**Vetoing one.** `project.devprune.json` is committed, so a declaration is the whole
team's, and a tree the project regenerates can be the one holding something on this
machine. `prunable.exclude` is the answer:

```json
{ "prunable": { "exclude": ["tools/vendor"] } }
```

Spelled the same way as a `path`, `tools/vendor`, `tools/vendor/`, `./tools/vendor`
and `tools\vendor` all match, and honoured from whichever file names it, because a veto
only ever deletes less. The entry it names is skipped entirely: not pruned, and not
reported. Write it into `.devprune.json`, never the shared file; the whole point is that
one person's answer does not become everybody's.

It is also the never-prune list for directories an adapter finds: a path named there,
anything inside it and any directory holding it is left alone by every adapter, `status`
and `doctor`. It is per repository. A directory named `.remember` is protected everywhere
with no entry.

Declaring and excluding one path in the **same** file is a typo, not a decision: the
exclusion wins, so the declaration never runs. `devp doctor` reports it. Across the two
files it is the intended use and stays silent.

**Where these files go.** The repository root, always. Every path inside them is relative
to that root, so a copy in a subdirectory parses, looks applied, and is read by nothing.
`devp doctor` warns about strays it finds; it does not move them, because moving one
changes what every path inside it means. When writing one for a user, write it at the
root of the repository, not beside the project it is about.

`project.devprune.json` is created by `devp config project . --team`, holding nothing but
its `$schema` line. Run that first if the file does not exist, then write the `prunable`
section into it, the `$schema` line is what gives the user completion and validation in
their editor, so do not write the file by hand without it.

When you fill this in for a user, name only directories you have confirmed are
regenerated, and give a `rebuild` you have actually seen work in that repository, not
a plausible-looking one. dev-prune will refuse a declaration whose path leaves the
repository, holds Git-tracked files, or whose `rebuild` names a tool the machine does not
have, and report it as `skipped_declaration`. It also reads the manifest the tool would
read, where there is one, and refuses `npm run build` against a `package.json` with no
`build` script, `make vendor` against a `Makefile` with no `vendor` target, or `uv run x`
against a `pyproject.toml` whose `[project.scripts]` has no `x`, note that
`[tool.uv.scripts]` is not a table uv reads, so a script declared only there does not
count. Those are reads, never runs, and a command shape they cannot resolve is allowed
through. That refusal is a backstop, not a substitute for checking.

`devp config project <PATH>` prints an **Effective values** table naming the file each
value in force came from, whenever both files exist. Prefer reading that over inferring
precedence from the two files yourself.

Only ever write `.devprune.json`. `devp config --update`, the workspace toggles and the
dashboard's `i` key all do, and none of them touches the shared file, a tool editing a
tracked file on somebody's branch is a change they did not ask for. Edit
`project.devprune.json` only when the user has asked for a project-wide decision, and tell
them it is a commit.

Either file failing to parse skips the repository and reports the syntax error rather
than falling back to defaults, the unreadable file may have been the one saying
`"ignore": true`. `devp doctor --fix` repairs the personal file by renaming it aside; it
reports a broken `project.devprune.json` and leaves it for `git checkout`.
