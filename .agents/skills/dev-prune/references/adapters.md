# Monorepos and adapters

Open this for what a package manager adapter claims, the opt-in adapters, and how a repository with many projects is handled.

## Opt-in adapters: command map

| The user wants | Run |
| :--- | :--- |
| "clean my Rust `target/` too" / "clean my Java/Gradle/Maven builds too" / "clean my Flutter build caches too" / "clean my Elixir `_build/` too" / "clean my C++ `vcpkg_installed/` too" / "clean my CMake `build/` too" / "clean my .NET `bin/` and `obj/` too" / "clean my Godot `.godot/` too" / "clean my Unity `Library/` too" / "clean my Unreal `Intermediate/` too" / "clean my Zig caches too" / "clean my Haskell `.stack-work/` or `dist-newstyle/` too" / "clean my sbt `target/` too" / "clean my Nx or Turborepo cache too" / "clean my PlatformIO `.pio/build` too" | `devp config set enable_cargo true` / `enable_gradle true` / `enable_maven true` / `enable_swift true` / `enable_dart true` / `enable_mix_build true` / `enable_vcpkg true` / `enable_cmake_build true` / `enable_dotnet_build true` / `enable_godot true` / `enable_unity true` / `enable_unreal true` / `enable_defold true` / `enable_cocos true` / `enable_zig true` / `enable_stack true` / `enable_cabal true` / `enable_sbt true` / `enable_nx_turbo true` / `enable_platformio true`, opt-in adapters, idle-gated separately by `build_idle_days` (45). cmake_build claims only a tree holding a `CMakeCache.txt` that names a source directory inside the same repository, so a `build/` made by hand is never touched. dotnet_build claims `bin/`+`obj/` only when `obj/project.assets.json` records this directory’s own project file. godot claims `.godot/` (and `.import/` on Godot 3) beside a `project.godot` that carries a `config_version=` line; the editor re-imports the assets the next time it opens the project. unity claims `Library/` and `Temp/` beside a `ProjectSettings/ProjectVersion.txt`, and refuses while `Temp/UnityLockfile` says the editor is open. unreal claims `DerivedDataCache/` and `Intermediate/` beside a `.uproject`, never `Saved/`, `Binaries/` or `Content/`. defold claims `build/` beside a `game.project`. cocos claims `library/` and `temp/` only when `package.json` names Cocos Creator, so a plain Node project is never touched. zig claims `.zig-cache/`, `zig-cache/` and `zig-out/` beside a `build.zig` that declares a `pub fn build`. stack claims `.stack-work/` beside a `stack.yaml` that names its `resolver:`. cabal claims `dist-newstyle/` beside a `cabal.project`; a lone `*.cabal` file is never claimed. sbt claims `target/` and `project/target/` beside a `build.sbt`. platformio claims `.pio/build/` beside a Git-tracked `platformio.ini`, and `.pio/libdeps/` too only when that file declares `lib_deps`; never `.pio/` as a whole, and it refuses when anything under the claimed directories is tracked. PlatformIO has no lockfile, so an unpinned `lib_deps` entry can come back as a newer release. |
| "make npm wait a month" / "give one adapter its own idle window" | `devp config set adapter_idle_days npm=30,cargo=90`, a floor per adapter, applied as `max(idle_days, build_idle_days, this)`; `-` clears it. `devp config wizard` edits it beside the adapter checklist, where a language heading sets every adapter under it at once |

## One repository, many projects

A repository is not assumed to be one project. dev-prune walks the root and up to six
levels below it, and every directory a package manager recognises is verified and pruned
on its own terms, uv, npm and cargo in one root, or spread across `frontend/`,
`services/api/` and `tools/cli/`. Output is by repository-relative path:

```
  • MyMonorepo → frontend/node_modules (412.7 MiB) [pnpm]
  • MyMonorepo → services/api/.venv (188.2 MiB) [uv]
  • MyMonorepo → tools/cli/target (1.41 GiB) [cargo]
```

Discovery never enters a dependency tree, a virtual environment, a hidden directory, or
a nested `.git`.

When npm, pnpm, yarn and bun all claim the same `node_modules`, one owner is chosen: the
`packageManager` field in `package.json`, else whichever manager's bookkeeping files are
inside the installed tree, else the most recently written lockfile. For Python, uv wins
over plain venv when `uv.lock` or `[tool.uv]` is present.

## Adapters

| Ecosystem | Detected by | Deletes | Verified with | Restored with |
| :--- | :--- | :--- | :--- | :--- |
| npm | `package-lock.json` | `node_modules` | `npm ci --dry-run --ignore-scripts` | `npm ci` |
| pnpm | `pnpm-lock.yaml` | `node_modules` | `pnpm install --lockfile-only --frozen-lockfile` | `pnpm install --frozen-lockfile` |
| yarn | `yarn.lock` | `node_modules` | `yarn install --immutable --mode update-lockfile` (Berry) | `yarn install --immutable` |
| bun | `bun.lockb`, `bun.lock` | `node_modules` | `bun install --frozen-lockfile --dry-run --ignore-scripts` | `bun install --frozen-lockfile` |
| uv | `uv.lock`, `[tool.uv]` | `.venv` | `uv lock --locked` | `uv sync` |
| venv | `requirements.txt` + `pyvenv.cfg` | every dir holding `pyvenv.cfg` | `requirements.txt` lists ≥1 package and accounts for every installed package | `python -m venv .venv && pip install -r requirements.txt` |
| pycache | `__pycache__` by name alone; `.pytest_cache`, `.mypy_cache`, `.ruff_cache` by their `CACHEDIR.TAG` | whichever of those it found | a `.py` file exists anywhere in the repository (rebuild-from-source proof) | none needed, Python, pytest, mypy or ruff regenerate it on their next run |
| poetry | `poetry.lock`, `[tool.poetry]` | `.venv` | `poetry check --lock`, plus no installed package missing from the lockfile | `poetry install` |
| pdm | `pdm.lock`, `[tool.pdm]` / `pdm.backend` | `.venv`, `__pypackages__` | `pdm lock --check` | `pdm install` |
| pipenv | `Pipfile` | `.venv` (in-project installs only) | `pipenv verify` | `pipenv install --deploy` |
| pixi | `pixi.toml`, `pixi.lock`, `[tool.pixi]` | `.pixi` | `pixi.lock` carries its `version:` and records at least one conda or PyPI package | `pixi install` |
| cargo *(opt-in)* | `Cargo.toml` | `target` | `cargo metadata --locked` | next `cargo build` |
| go | `go.mod` | `vendor` | `go mod download` | `go mod vendor` |
| composer | `composer.json` | `vendor` (skipped when it holds a `vendor/bundle`) | `composer validate --no-check-publish --no-check-all` | `composer install` |
| bundler | `Gemfile` | `vendor/bundle` (vendored installs only) | `bundle lock --check` | `bundle install` |
| cocoapods | `Podfile` | `Pods` | `Podfile.lock` has its `SPEC CHECKSUMS` section and is no older than the `Podfile` | `pod install` |
| mix | `mix.exs` | `deps` (never `_build`) | `mix.lock` is a complete Elixir map and no older than `mix.exs` | `mix deps.get` |
| terraform | any `*.tf` / `*.tf.json` | `.terraform/providers` (never `environment`, `terraform.tfstate` or `modules`) | `.terraform.lock.hcl` records at least one provider | `terraform init -backend=false` |
| gradle *(opt-in)* | `build.gradle[.kts]` / `settings.gradle[.kts]` | `build`, `.gradle` | manifest present and readable (rebuild-from-source proof) | next `./gradlew build` |
| maven *(opt-in)* | `pom.xml` | `target` | `pom.xml` present and looks like a Maven manifest | next `mvn package` |
| swift *(opt-in)* | `Package.swift` | `.build` (never `.swiftpm`) | `Package.swift` declares a `Package(` (rebuild-from-source proof) | next `swift build` |
| dart *(opt-in)* | `pubspec.yaml` | `.dart_tool` (never `build`) | `pubspec.lock` has a `packages:` section and is no older than `pubspec.yaml` | `dart pub get` / `flutter pub get` |
| mix_build *(opt-in)* | `mix.exs` | `_build` (never `deps`) | `mix.exs` and `mix.lock` both present | next `mix compile` |
| vcpkg *(opt-in)* | `vcpkg.json` | `vcpkg_installed` (never `build`) | `vcpkg.json` parses and declares a non-empty `dependencies` list | next `vcpkg install` |
| cmake_build *(opt-in)* | `CMakeLists.txt` | any tree holding a `CMakeCache.txt` (`build`, `cmake-build-debug`, `out/build/<preset>`) | the tree's own `CMakeCache.txt` records a `CMAKE_HOME_DIRECTORY` that still holds a `CMakeLists.txt` and sits inside this repository | next `cmake -S . -B <dir> && cmake --build <dir>` |
| dotnet_build *(opt-in)* | `*.csproj` / `*.fsproj` / `*.vbproj` | `bin`, `obj` | `obj/project.assets.json` parses and records this directory's own project file; `bin` only alongside that proven `obj`, and only when it holds nothing but `Debug`/`Release` directories | next `dotnet build` |
| godot *(opt-in)* | `project.godot` | `.godot` (Godot 4), `.import` (Godot 3) | `project.godot` is readable and carries a `config_version=` line | editor re-imports on next open, or `godot --headless --import` |
| unity *(opt-in)* | `ProjectSettings/ProjectVersion.txt` | `Library`, `Temp` (never `Assets`, `Packages` or `ProjectSettings`) | `ProjectVersion.txt` carries an `m_EditorVersion:` line, and `Temp/UnityLockfile` is absent (an open editor is refused, not raced) | editor re-imports on next open |
| unreal *(opt-in)* | any `*.uproject` file | `DerivedDataCache`, `Intermediate` (never `Saved`, `Binaries` or `Content`) | the `.uproject` parses as JSON with a `"FileVersion"` key | editor rebuilds the DDC on next open; regenerate project files for the IDE |
| defold *(opt-in)* | `game.project` | `build` (never `.internal` or `assets`) | `game.project` carries a `[project]` section | next build from the editor or `bob.jar` |
| cocos *(opt-in)* | `package.json` naming Cocos Creator | `library`, `temp` (never `build`, which is exported output) | `package.json` names `"creator"` or a `cocos-creator` engine, so a plain Node project is never claimed | editor re-imports on next open |
| zig *(opt-in)* | `build.zig` | `.zig-cache`, `zig-cache`, `zig-out` | `build.zig` declares a `pub fn build` | next `zig build` |
| stack *(opt-in)* | `stack.yaml` | `.stack-work` | `stack.yaml` names its `resolver:` (or `snapshot:`) | next `stack build` |
| cabal *(opt-in)* | `cabal.project` | `dist-newstyle` | `cabal.project` declares its `packages` (a lone `*.cabal` is never claimed) | next `cabal build` |
| sbt *(opt-in)* | `build.sbt` | `target`, `project/target` | `build.sbt` carries a setting, or `project/build.properties` pins `sbt.version` | next `sbt compile` |
| nx_turbo *(opt-in)* | `nx.json`, `turbo.json` or `turbo.jsonc` | `.nx/cache`, `.nx/workspace-data`, `.turbo/cache` (everything else under `.nx/` and `.turbo/` is left alone) | the config file is tracked in git, a JavaScript lockfile is present, and nothing under the cache is tracked (git that cannot answer refuses) | next `nx <target>` or `turbo run <task>` recomputes it |
| PlatformIO *(opt-in)* | `platformio.ini` | `.pio/build`, and `.pio/libdeps` when `lib_deps` is declared | `platformio.ini` tracked in Git, nothing tracked under the claimed directories | next `pio run` (libraries: `pio run` or `pio pkg install`) |

cargo, gradle, maven, swift, dart, mix_build, vcpkg, cmake_build, dotnet_build, godot, unity, unreal, defold, cocos, zig, stack, cabal, sbt, nx_turbo, platformio and platformio ship **disabled**,
a build directory takes far longer to regenerate than a dependency directory (a full
recompile, not a download). Enable them with `devp config set enable_cargo true` /
`enable_gradle true` / `enable_maven true` / `enable_swift true` / `enable_dart true` /
`enable_mix_build true` / `enable_vcpkg true` / `enable_cmake_build true` / `enable_dotnet_build true` / `enable_godot true` / `enable_unity true` / `enable_unreal true` / `enable_defold true` / `enable_cocos true` / `enable_zig true` / `enable_stack true` / `enable_cabal true` / `enable_sbt true` / `enable_nx_turbo true` / `enable_platformio true`; while disabled
they are invisible (not detected, not listed, `--only cargo` prunes nothing). Their candidates also wait for
`build_idle_days` (45 by default), applied as the **maximum** of it and the
repository's effective `idle_days`, the build-tool gate can only ever make pruning
later, never earlier.

Any single adapter can wait longer still: `adapter_idle_days` (`cargo=90,npm=30`) is a
per-adapter floor, applied as `max(idle_days, build_idle_days, adapter_idle_days[name])`,
it can raise one adapter's window and never lower it.

bundler and pipenv claim only the in-repository install, `vendor/bundle` after
`bundle config set path vendor/bundle`, and `.venv` under `PIPENV_VENV_IN_PROJECT`.
Their defaults are shared stores under the user's home, which dev-prune never touches,
not as a prune and not through `devp caches` either: those directories are where other
projects' dependencies are installed, not a cache. If the user asks why a Ruby or
Pipenv project reclaims nothing, that is the answer.

Any adapter, opt-in or not, can be switched off with `disabled_adapters`, that one is
a preference, not a safety gate.

Every verification command is **read-only**. A lockfile that has drifted from its
manifest is a refusal, not something to quietly fix, a prune pass can be started by the
scheduler, and it must never leave a modified tracked file behind. Each adapter's writing
form (`npm install --package-lock-only`, `uv lock`, `cargo generate-lockfile`,
`go mod tidy`, …) runs in exactly two cases: no lockfile exists at all, or the user set
`allow_manifest_rewrite true`.
