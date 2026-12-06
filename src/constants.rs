// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

// Centralized application constants and default configurations.
//
// Serves as the single source of truth for app metadata, versioning,
// default thresholds, and file paths.

/// Application crate version derived dynamically from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The marker `devp trust` looks for when reading another copy's version.
///
/// A binary cannot be asked its version without running it, and `devp trust` must not
/// run the files it reports on — on Windows one of them is `devpw.exe`, which is linked
/// for the GUI subsystem, so a shell that invokes it waits forever. So every build
/// carries its version as a fixed string in its own bytes and the report reads it off
/// the disk.
pub const VERSION_STAMP_MARK: &str = "dev-prune-build-stamp/";

/// The stamp this build carries, which is what the scan above finds.
///
/// The mark is written out again here rather than composed from `VERSION_STAMP_MARK`,
/// because `concat!` takes literals and not constants. That leaves two copies of the
/// mark in every binary — this one, and the search literal itself — so the scan
/// validates what follows each hit and keeps the first that parses as a version rather
/// than trusting the first hit.
pub const VERSION_STAMP: &str =
    concat!("dev-prune-build-stamp/", env!("CARGO_PKG_VERSION"), "/end");

/// The stamp, kept in the compiled binary by being an exported symbol nothing may drop.
///
/// `#[used]` binds the compiler and not the linker, and both `/OPT:REF` and
/// `--gc-sections` are free to remove a static that nothing reads. Exporting the symbol
/// as well is what survives them. Neither is proof on three platforms, which is why
/// `trust`'s tests scan the test executable for this string rather than assume it is
/// there — a stamp the linker quietly removed would turn every version in the report
/// into "not stamped", and nothing else would notice.
#[used]
#[unsafe(no_mangle)]
pub static DEV_PRUNE_BUILD_STAMP: &str = VERSION_STAMP;

/// Minimum supported Rust version, derived dynamically from `rust-version` in
/// `Cargo.toml` — which is the single source of truth for the MSRV. Only `cargo
/// install` users ever meet it; every other channel ships a prebuilt binary.
pub const MSRV: &str = env!("CARGO_PKG_RUST_VERSION");

/// Application name.
pub const APP_NAME: &str = "dev-prune";

/// Author of dev-prune.
pub const AUTHOR: &str = "VKrishna04";

/// Canonical source repository.
///
/// The one in `Cargo.toml` is only visible to people who already found the crate. This
/// one is compiled into the binary, so a copy of the executable still says where it came
/// from.
pub const REPO_URL: &str = "https://github.com/Life-Experimentalist/dev-prune";

/// Project homepage.
pub const HOMEPAGE_URL: &str = "https://devprune.vkrishna04.me";

/// The one-line credit printed under interactive output.
///
/// Deliberately plain text in plain sight: it is not obfuscated, not assembled at
/// runtime, and not checked anywhere. Anyone may fork this project and change this line
/// — the Apache-2.0 licence says so, and nothing in the code argues. It exists so that
/// the common case, someone running the published binary, shows where it came from.
pub const ATTRIBUTION_LINE: &str =
    "dev-prune · made with ♥ by VKrishna04 · github.com/Life-Experimentalist/dev-prune";

/// What the banner says the tool is, in one line.
///
/// The framing people arrive with is "the `node_modules` cleaner". That was fair when
/// there were four adapters and has been wrong for a long time — and the banner is the
/// first screen of every interactive command, so it is the cheapest place to correct it.
/// No count of package managers here on purpose: a number in a banner is a number that
/// goes stale the next time an adapter lands.
pub const TAGLINE: &str = "Every dependency directory on this machine, in one command.";

/// The half of the pitch that is a promise rather than a description.
///
/// It sits under [`TAGLINE`] because "deletes directories" is the part a new user is
/// right to be nervous about, and the answer to it should not be three screens away in
/// the README. Both halves of the sentence are load-bearing: the lockfile rule is what
/// the engine actually enforces, and `restore --last-run` is what covers the case where
/// the rule was satisfied and the user still wanted the directory back. It named `undo`
/// for six releases, which reverses an `init` or a `link` and has never put a directory
/// back — the one promise on the first screen pointed at the wrong command.
pub const TAGLINE_SAFETY: &str =
    "Only what a lockfile can rebuild, and `devp restore --last-run` puts it back.";

/// The licence sentence under the declaration, in both wizard paths.
///
/// Apache-2.0 needs no click-through and this is not one: the licence governs use
/// whether or not anybody reads this line. It is here because the screen it sits on is
/// the first thing a new user meets, and a tool that deletes directories should say what
/// it does and does not promise at that moment rather than in a file called LICENSE.md.
/// Sections 7 and 8 are named so the disclaimer can be checked rather than taken on
/// trust.
pub const LICENCE_NOTICE: &str =
    "Apache-2.0 sections 7-8: no warranty, no liability. Using it accepts that.";

/// The body of `devp --version`.
///
/// Built at runtime rather than with `concat!`, which only takes literals and would mean
/// spelling the author and the URL a second time. Two copies of a string are two things
/// that can disagree, and this one exists precisely so that a stray copy of the binary
/// can still be traced back.
pub static LONG_VERSION: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "{VERSION}\n\
         author:     {AUTHOR}\n\
         repository: {REPO_URL}\n\
         homepage:   {HOMEPAGE_URL}\n\
         license:    Apache-2.0"
    )
});

/// How many prune passes `devp stats` keeps a summary of.
///
/// The registry is rewritten in full on every save, so this list is a file-size decision
/// as much as a display one. Fifty passes is roughly a year of a fortnightly schedule.
pub const PRUNE_HISTORY_LIMIT: usize = 50;

/// Name of the append-only prune log, beside the registry.
///
/// Separate from `registry.json` because the two have opposite shapes. The registry is
/// rewritten in full on every save and every command loads it, so a per-directory record
/// of every pass ever run would be paid for by `devp status`. This file is read by one
/// command.
pub const PRUNE_LOG_FILENAME: &str = "prune-log.jsonl";

/// How many passes the prune log keeps in full, per-directory detail.
///
/// Not the same decision as [`PRUNE_HISTORY_LIMIT`], and deliberately a different number:
/// that one is four integers per pass inside a file every command parses, this one is a
/// line per pass in a file only `devp history` opens. A hundred passes of a realistic
/// size is well under a megabyte; the oldest come off the front.
pub const PRUNE_LOG_LIMIT: usize = 100;

/// The release `devp history` starts recording per-directory detail in.
///
/// Passes older than this exist — [`PRUNE_HISTORY_LIMIT`] summaries of them are in the
/// registry — but with four numbers each and no directory list. `devp history` shows them
/// anyway, marked, because a machine that has pruned for a year and shows an empty log
/// reads as data loss rather than as a format that changed.
pub const PRUNE_LOG_STARTS_AT: &str = "1.17.0";

/// How many restore measurements one adapter's throughput average is worth.
///
/// Past this, the running totals are halved before the new sample is added, so the
/// average follows the machine rather than remembering a disk it no longer has. A plain
/// lifetime mean would quote a spinning-rust number years after the SSD went in.
pub const RESTORE_RATE_SAMPLE_CAP: u32 = 20;

/// The shortest restore worth learning a throughput from, in milliseconds.
///
/// A restore that returned in under this is a manager deciding it had nothing to do —
/// the packages were still in its cache, or already on disk. Averaging those in would
/// claim a rate no cold restore can reach.
pub const RESTORE_RATE_MIN_MILLIS: u64 = 250;

/// The release that started recording per-repository totals and the pass history.
///
/// A machine that pruned for months on 1.0.0 has a large lifetime total and no history at
/// all, and reading that as "nothing was ever pruned here" would be wrong. Both `devp
/// stats` and its `--json` document quote this version so the gap is explained rather than
/// looking like data loss. It is deliberately not [`VERSION`]: it names the release the
/// format changed in, and does not move again.
pub const HISTORY_STARTS_AT: &str = "1.1.0";

/// Default idle threshold in days before a repository is eligible for pruning.
pub const DEFAULT_IDLE_DAYS: u64 = 15;

/// Default idle threshold for *build-tree* directories, in days.
///
/// Applies to every adapter that answers [`crate::adapters::PackageManager::opt_in`].
/// Deliberately longer than [`DEFAULT_IDLE_DAYS`],
/// because those directories come back by recompiling the whole project rather than by
/// re-downloading a dependency tree, so the bar for "nobody will miss this" sits
/// higher. The engine applies `max(build_idle_days, idle_days)`.
///
/// Three times the dependency window and no more: 60 days was long enough that a
/// project touched once a quarter never became a candidate at all, which is not
/// caution, it is the feature never firing.
pub const DEFAULT_BUILD_IDLE_DAYS: u64 = 45;

/// The cache size cap the first run suggests, in gibibytes.
///
/// Not a default: `cache_max_gb` is empty until someone puts a number in it, and an
/// empty map means no cache is ever called too big. This is the figure the suggestions
/// screen and `devp config recommended` offer, and 10 GiB is where it sits because that
/// is the size at which a download cache stops being a time-saver and starts being the
/// largest directory on the disk — a `uv` cache measured on the author's machine had
/// passed it while every project it served fit in a tenth of that.
pub const RECOMMENDED_CACHE_MAX_GB: u64 = 10;

/// The `cache_max_gb` key that caps every manager without naming one.
///
/// A word rather than `*`, because the caps are typed at a shell: a glob would need
/// quoting in every example the docs print and in every one somebody copies, and would
/// be silently expanded by the shells that do not need it. `default=10,npm=4` also says
/// what it does without a legend.
pub const CACHE_CAP_DEFAULT_KEY: &str = "default";

/// A size in gigabytes typed without a unit that is probably meant as megabytes, from
/// this value up. Writing `G` after it settles the question.
pub const CACHE_SIZE_LOOKS_LIKE_MB: u64 = 500;

/// What the first run suggests for `cache_max_gb`.
///
/// [`RECOMMENDED_CACHE_MAX_GB`] written out, because the suggestion table holds
/// `&'static str` values and there is no formatting at compile time. A test in
/// `commands::config` fails if the two ever stop agreeing.
pub const RECOMMENDED_CACHE_CAP: &str = "default=10";

/// One gibibyte, for turning `cache_max_gb` into the byte count a cache is measured in.
pub const BYTES_PER_GIB: u64 = 1024 * 1024 * 1024;

/// Whether the scheduled pass clears an over-limit cache. Off: nothing outside the
/// repositories is deleted until someone says so. See `Settings::cache_auto_trim`.
pub const DEFAULT_CACHE_AUTO_TRIM: bool = false;

/// The per-cache size limit, in gibibytes, that `cache_auto_trim` acts on.
///
/// Twenty because a Go build cache that size is already more than a year of ordinary
/// builds needs, while the incident this exists for (159 GiB on a system drive) is
/// nearly an order of magnitude past it. Applied to each cache on its own.
pub const DEFAULT_CACHE_LIMIT_GIB: u64 = 20;

/// The smallest `cache_limit_gib` accepted. Zero would mean "clear it on every pass".
pub const MIN_CACHE_LIMIT_GIB: u64 = 1;

/// Whether a repository whose drive came back at another mount point is re-pointed to
/// it. On: a disk that returns as `F:` or `/media/me/disk1` is the same disk. See
/// `Settings::auto_follow_drives`.
pub const DEFAULT_AUTO_FOLLOW_DRIVES: bool = true;

/// Shown while `devp trust` and the configurator ask the OS about the scheduler and
/// Git hooks, then overwritten in place. Kept here because its width is what the
/// erase writes over, so the two must not be able to drift apart.
pub const READING_MACHINE: &str = "Reading this machine (scheduler, Git hooks)";

/// Default interval in days between background daemon prune runs.
pub const DEFAULT_CHECK_INTERVAL_DAYS: u64 = 2;

/// Whether the setup pass installs the OS scheduler.
///
/// On. A pruner that has to be remembered is a pruner that never runs; the scheduled
/// pass is the product, not an extra. It is still bounded by everything an interactive
/// run is bounded by — idle threshold, lockfile verification, per-repo opt-outs — and
/// `devp daemon uninstall` (or `devp config set auto_daemon false`) removes it.
pub const DEFAULT_AUTO_DAEMON: bool = true;

/// Whether the setup pass installs the global Git auto-registration hooks.
///
/// On, but conditionally: installation is skipped, not forced, when `core.hooksPath`
/// already belongs to husky, pre-commit or lefthook.
pub const DEFAULT_AUTO_HOOKS: bool = true;

/// Whether dev-prune installs its missing integrations by itself.
///
/// On. The pass runs once per installed version — on first run, and again after an
/// upgrade — and only creates what is absent. Set to `false`, or export
/// `DEV_PRUNE_NO_AUTO_SETUP`, to manage the integrations entirely by hand.
///
/// The environment variable is symmetric: with it set, `devp uninstall` leaves those
/// same hand-managed integrations — the scheduler, the agent skills, the install
/// directories guessed from the home folder — alone too, and says so. "Entirely by
/// hand" has to include the removal, or the variable's promise only holds until the
/// day you uninstall.
pub const DEFAULT_AUTO_SETUP: bool = true;

/// Default for whether `link` and `init` write a `.devprune.json` into repositories
/// they register.
///
/// Off: most repositories are fine on the defaults, and a config file dropped into
/// every repo is litter. The setting exists for people who tune repositories
/// individually often enough that creating the file by hand every time is the chore.
pub const DEFAULT_AUTO_CONFIG: bool = false;

/// Default setting for requiring interactive confirmation before pruning.
pub const DEFAULT_REQUIRE_CONFIRMATION: bool = true;

/// Language for dev-prune's own headings and summary lines.
///
/// English, and English is also the fallback for every key a translation has not
/// reached yet -- see [`crate::i18n`]. Deliberately not derived from the operating
/// system locale: a machine configured in one language has said nothing about what
/// language its owner wants their build tools in.
pub const DEFAULT_LANGUAGE: &str = "en";

/// Default size floor, in MiB, below which a bloat directory is left alone.
///
/// Zero — every recognised directory is a candidate. Raising it trades a little disk
/// space for fewer reinstalls: deleting a 3 MiB `node_modules` costs a full `npm ci`
/// and reclaims almost nothing.
pub const DEFAULT_MIN_SIZE_MB: u64 = 0;

/// How far below a repository root project discovery descends, by default.
///
/// Six covers `packages/scope/name/…` monorepo layouts with room to spare while keeping
/// the walk bounded on repositories with deep source trees. Configurable with
/// `devp config set scan_depth`, and per repository with `"scan_depth"` in
/// `.devprune.json`, because "deep enough" is a property of the layout, not of the tool.
pub const DEFAULT_SCAN_DEPTH: usize = 6;

/// Upper bound accepted for `scan_depth`.
///
/// Not a matter of taste. The walk is breadth-first over every directory that is not
/// excluded, so cost grows with the tree, and a repository with a deep generated tree
/// (a Bazel `bazel-out`, a `.terraform` provider cache) can turn an unbounded walk into
/// a multi-minute stall on a background pass nobody is watching.
pub const MAX_SCAN_DEPTH_LIMIT: usize = 32;

/// Ceiling on the threads `devp status` uses to size repositories.
///
/// The scan is one independent file-system walk per repository, so it is bound by the
/// disk rather than the CPU and oversubscribing the cores is what makes it fast. The
/// ceiling exists anyway: past this point a spinning disk spends its time seeking
/// between trees instead of reading them, and a laptop under a background pass should
/// still be usable.
pub const STATUS_SCAN_MAX_THREADS: usize = 32;

/// Threads per reported core for the status scan. Above one because the scan waits on
/// the disk far more than on the CPU; well below what the disk will queue, because past
/// that point the extra threads only take turns.
pub const STATUS_SCAN_THREADS_PER_CORE: usize = 2;

/// Ceiling on the default thread count of the `devp caches` walks (sizing the caches and
/// counting the repositories behind them).
///
/// Measured on a 16-core Windows machine with 98 worktrees registered: 4 and 8 threads
/// both counted dependents in 23 s, 16 took 29 s and 32 took 29 to 42 s, with kernel time
/// rising from 137 s to 208 s. Those walks are mostly metadata calls that the file system
/// and any filter driver serialise, so extra threads queue behind each other instead of
/// overlapping. Six sits on the plateau, and leaves room for the other walk that now runs
/// beside it. An explicit [`STATUS_SCAN_THREADS_ENV`] still goes up to
/// [`STATUS_SCAN_MAX_THREADS`].
pub const CACHE_WALK_MAX_THREADS: usize = 6;

/// Floor of that default, so a two-core machine still overlaps the waits it has.
pub const CACHE_WALK_MIN_THREADS: usize = 4;

/// Overrides the computed status-scan thread count. Clamped to
/// [`STATUS_SCAN_MAX_THREADS`]; `1` forces a sequential scan.
pub const STATUS_SCAN_THREADS_ENV: &str = "DEV_PRUNE_SCAN_THREADS";

/// How many lines of a failed command's output are relayed into a report.
///
/// A failing `npm ci` prints its whole usage screen. Six lines is enough for the error
/// and its cause, and short enough that the prune report around it is still readable;
/// the rest is reachable through the log file the condensed output still names.
pub const TOOL_OUTPUT_MAX_LINES: usize = 6;

/// Directory names that mean "the contents of this are disposable".
///
/// Matched against a repository's *ancestors*, never against the repository directory
/// itself: a project may legitimately be called `cache`, but a checkout sitting inside
/// one is something a tool put there. Editor and agent plugin managers clone into
/// directories like `~/.claude/plugins/cache/temp_git_<id>`, which is nowhere near the OS
/// temp directory and is deleted just as fast; twenty-eight of those reached one
/// registry before this list existed.
pub const EPHEMERAL_ANCESTORS: &[&str] = &["cache", ".cache", "Cache", "Caches", "tmp", ".tmp"];

/// Repository directory *names* that mean the same thing, wherever they are.
///
/// The ancestor list above only catches a throwaway clone that a tool was polite enough
/// to put under a directory called `cache`. These prefixes catch the clone itself:
/// `temp_git_1787245534782` is a checkout some plugin manager made, named after the
/// millisecond it made it, and it will be gone before the next prune pass. Registering
/// one strands a dead entry in the registry the moment the tool cleans up after itself.
///
/// A prefix rather than a substring, and deliberately narrow: `temporary-fixes` and
/// `my-temp-git-notes` are real repositories somebody named badly, and refusing to track
/// a real workspace is the worse of the two errors.
pub const EPHEMERAL_REPO_PREFIXES: &[&str] = &["temp_git_", "tmp_git_"];

/// Path fragments that mark a registry entry as an ephemeral AI-agent worktree.
///
/// Claude Code, Cursor, Conductor and Aider all park their disposable worktrees under a
/// dot-directory named like `<tool>/worktrees/<branch>`, inside the repository they
/// belong to. Those checkouts vanish when the session ends, so a registered one whose
/// path is gone is routine churn, not a moved project: the registry heals it by dropping
/// the entry instead of hunting for a new location.
///
/// Matched against a lowercased, forward-slash-normalised path, so each fragment is
/// spelled once with `/` separators and keeps its leading and trailing slash. The
/// anchoring is what stops a real repository named `myclaude` or `worktrees-tool` from
/// matching.
pub const EPHEMERAL_WORKTREE_FRAGMENTS: &[&str] = &[
    "/.claude/worktrees/",
    "/.cursor/worktrees/",
    "/.conductor/worktrees/",
    "/.aider/worktrees/",
    "/.agents/worktrees/",
    "/.worktrees/",
];

/// The line prefix in a linked worktree's `.git` *file* that names its metadata
/// directory inside the main repository (`gitdir: <main>/.git/worktrees/<name>`).
pub const GITDIR_PREFIX: &str = "gitdir:";

/// Whether an adapter whose sync command edits tracked manifests may run it.
///
/// Off. `cargo generate-lockfile` re-resolves every dependency and rewrites
/// `Cargo.lock`; `go mod tidy` edits `go.mod` and `go.sum` and can drop requirements.
/// A cleanup tool that silently changes files Git tracks has done something the user
/// did not ask for, so these run read-only and this switch is the informed opt-in.
pub const DEFAULT_ALLOW_MANIFEST_REWRITE: bool = false;

/// Whether the setup pass installs the Git hooks in front of another tool's.
///
/// Off. Chaining is behaviour-preserving — every hook is forwarded on and
/// `devp hook uninstall` restores the original `core.hooksPath` — but it still rewires
/// somebody else's Git configuration, which is not a thing to do unasked. Turn it on
/// with `devp config set auto_hooks_chain true`, or do it once with
/// `devp hook install --chain`.
pub const DEFAULT_AUTO_HOOKS_CHAIN: bool = false;

/// GitHub releases page, shown whenever an upgrade is relevant.
pub const RELEASES_URL: &str = "https://github.com/Life-Experimentalist/dev-prune/releases";

/// The shell installer, printed as an upgrade command and re-run by `devp update
/// --install` when the running binary came from it.
pub const INSTALL_SH_URL: &str = "https://devprune.vkrishna04.me/install.sh";

/// The PowerShell installer — same two callers as [`INSTALL_SH_URL`].
pub const INSTALL_PS1_URL: &str = "https://devprune.vkrishna04.me/install.ps1";

/// The release page for the latest published release.
///
/// Contacted by `devp update` and by the interval-gated check behind
/// `run`/`status`/`init` (off via `update_check false` or `DEV_PRUNE_OFFLINE`). See the
/// network policy in `docs/PRIVACY.md`.
///
/// Deliberately the website, not `api.github.com`. GitHub redirects this page to
/// `releases/tag/<tag>`, and the tag is read out of that `Location` header without
/// following it — nothing else about the page is needed. The API endpoint that used to
/// answer the same question allows an unauthenticated address sixty requests an hour
/// and answered `403` once a busy laptop had spent them, which made `devp update` say
/// the network was down when it was not. The website has no per-address quota.
///
/// Both resolve the release GitHub has marked *latest*, which is the newest binary
/// release and nothing else: the extension's releases are published with
/// `make_latest: false` precisely so they never surface here. They must not. The tag
/// read from here is fed to [`compare_versions`](crate::commands::update::compare_versions)
/// after a leading `v` is stripped, and a `vscode-v0.4.0` tag arriving here would leave
/// every installed copy unable to compare its own version for as long as that release
/// stayed newest.
pub const LATEST_RELEASE_URL: &str =
    "https://github.com/Life-Experimentalist/dev-prune/releases/latest";

/// GitHub API endpoint listing releases newest-first, for the extension `.vsix`.
///
/// The extension ships on its own tags (`vscode-v*`) and its own release page, because
/// its version is its own and it changes on its own schedule — see
/// `.github/workflows/release-extension.yml`. That is also why this is a listing rather
/// than the redirect behind [`LATEST_RELEASE_URL`]: there is no "latest release whose tag
/// starts with" endpoint, so the caller walks the page and takes the first match.
///
/// One page is enough by a wide margin. The extension would have to go a hundred binary
/// releases without a single release of its own before its newest fell off the end, and
/// the fallback degrades to "install it by hand" rather than to anything wrong.
pub const RELEASES_LIST_API_URL: &str =
    "https://api.github.com/repos/Life-Experimentalist/dev-prune/releases?per_page=100";

/// Tag prefix identifying a release of the VS Code extension rather than of the binary.
pub const VSCODE_RELEASE_TAG_PREFIX: &str = "vscode-v";

/// Where a release's assets live, with `{tag}` standing in for `v1.4.0`.
///
/// Used by `devp update --install` to fetch the uncompressed binary and its `.sha256`
/// sidecar. Deliberately the plain `releases/download` path rather than an API endpoint:
/// it needs no token, is not rate-limited per-IP the way `api.github.com` is, and is the
/// same URL a person would click on the release page.
pub const RELEASE_DOWNLOAD_BASE: &str =
    "https://github.com/Life-Experimentalist/dev-prune/releases/download";

/// Where a SHA-256 becomes a scan report, with the digest appended as the last segment.
///
/// `devp trust` prints one of these per executable it owns. It is a *lookup* by hash and
/// nothing more: the digest is computed locally, the URL is printed rather than fetched,
/// and no part of dev-prune ever uploads a file anywhere. The reason it exists is that an
/// antivirus judges the bytes on the disk in front of it, not the asset on a release
/// page — so the only hash worth showing someone is the one their own copy has.
pub const VIRUSTOTAL_FILE_BASE: &str = "https://www.virustotal.com/gui/file";

/// The release-asset name for one platform, without the `.sha256` suffix.
///
/// This is a contract with the packaging steps in `.github/workflows/release.yml`, which
/// build these exact names. A mismatch is not a compile error and not a test failure —
/// it is a self-update that 404s on the day of a release — so the two are commented as
/// referring to each other.
///
/// `None` on a platform the release does not build for, which is how a source build on,
/// say, FreeBSD declines the direct route instead of downloading a Linux binary.
pub fn release_asset_name(version: &str) -> Option<String> {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "darwin",
        "linux" => "linux",
        _ => return None,
    };
    // The release publishes `x64`/`arm64`/`x86`, not Rust's target-arch spellings.
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return None,
    };
    // Only Windows ships a 32-bit build; on any other OS `x86` has no asset.
    if arch == "x86" && os != "windows" {
        return None;
    }
    let ext = if os == "windows" { ".exe" } else { "" };
    Some(format!("dev-prune-v{version}-{os}-{arch}{ext}"))
}

/// The release-asset name for the windowless scheduler binary, without the `.sha256`
/// suffix.
///
/// Same contract, same workflow: the Windows packaging step in
/// `.github/workflows/release.yml` publishes this exact name beside the console asset,
/// so the self-update can bring `devpw.exe` forward with the same verified-download
/// path it uses for the console binary. Windows-only because the windowless twin is:
/// no other platform has a subsystem split to paper over.
#[cfg(windows)]
pub fn windowless_release_asset_name(version: &str) -> Option<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return None,
    };
    Some(format!("devpw-v{version}-windows-{arch}.exe"))
}

/// Whether the periodic release check runs. On by default — see `Settings::update_check`.
pub const DEFAULT_UPDATE_CHECK: bool = true;

/// Whether a known-newer release installs itself at the end of a prune pass. On by
/// default — see `Settings::auto_update`.
pub const DEFAULT_AUTO_UPDATE: bool = true;

/// Whether the installed version is pinned where it is. Off by default, and the only
/// setting that outranks every other update path -- see `Settings::version_lock`.
pub const DEFAULT_VERSION_LOCK: bool = false;

/// Whether a dry run ends with the switched-off-adapter recommendations. On by
/// default; see `Settings::recommendations`.
pub const DEFAULT_RECOMMENDATIONS: bool = true;

/// Default interval, in days, between automatic release checks.
///
/// A week. Frequent enough that a security fix is not missed for long, rare enough that
/// it is invisible in day-to-day use. Override with
/// `devp config set update_check_interval_days`.
pub const UPDATE_CHECK_INTERVAL_DAYS: i64 = 7;

/// Default timeout for the release check. Short on purpose — this is a convenience,
/// and a user waiting on a hung socket is worse than not knowing. Override with
/// `devp config set update_check_timeout_secs` when a proxy needs longer.
pub const UPDATE_CHECK_TIMEOUT_SECS: u64 = 5;

/// Timeout for downloading a release binary in `devp update --install`.
///
/// Far longer than [`UPDATE_CHECK_TIMEOUT_SECS`], which only reads a few hundred bytes
/// of JSON: this pulls several megabytes, and a slow connection is not an error.
pub const UPDATE_DOWNLOAD_TIMEOUT_SECS: u64 = 300;

/// Name of the registry JSON file.
pub const REGISTRY_FILENAME: &str = "registry.json";

/// Config directory name under user config root.
pub const CONFIG_DIR_NAME: &str = "dev-prune";

/// Global environment variable name to override config directory location.
pub const ENV_CONFIG_DIR_OVERRIDE: &str = "DEV_PRUNE_CONFIG_DIR";

/// Prefix of the per-engine stamp a completed volume dry run leaves in the config
/// directory (`volume-pick-docker.stamp` holds the Unix time it finished). The real
/// `--include-volumes` pick list only arms while a stamp is fresh, so the first time
/// anyone types the real command they get the dry run instead of a deletion prompt.
pub const VOLUME_PICK_STAMP_PREFIX: &str = "volume-pick-";

/// Extension of the volume dry-run stamp file.
pub const VOLUME_PICK_STAMP_SUFFIX: &str = ".stamp";

/// How long a completed volume dry run arms the real pick list, in seconds.
///
/// Long enough to read the list and retype the line; short enough that a list read
/// this morning cannot authorize a deletion this afternoon, when the volumes on it
/// may no longer be the unused ones.
pub const VOLUME_PICK_WINDOW_SECS: u64 = 600;

/// The run lock in the config directory. One per device: every command that prunes or
/// rewrites the registry for a whole pass holds it, so two copies of devp (or the
/// scheduler, a git hook and a person) cannot work on the same repositories at once.
pub const RUN_LOCK_FILENAME: &str = "run.lock";

/// Keys of the three `key=value` lines the lock holder writes into the lock file, so a
/// second devp can say who it is waiting on.
pub const RUN_LOCK_KEY_PID: &str = "pid";
pub const RUN_LOCK_KEY_VERSION: &str = "version";
pub const RUN_LOCK_KEY_SINCE: &str = "since";

/// Top-level `registry.json` key recording the devp version that last saved the file.
/// A devp older than that version refuses to save over it.
pub const REGISTRY_WRITER_KEY: &str = "written_by";

/// File in the config directory recording the first-run answer to "may dev-prune set
/// itself up?" — `granted` or `declined`. Its absence means the question has never been
/// asked, or that `devp uninstall` put it back that way. Separate from the version
/// stamp on purpose: the stamp is rewritten on every upgrade, and an answer somebody
/// gave once must survive all of them.
pub const SETUP_CONSENT_FILE: &str = "setup-consent";

/// Environment variable that suppresses the automatic setup pass entirely.
///
/// For images, CI and anyone who wants the binary and nothing else. `devp setup` still
/// works when it is set — this only governs the unattended pass.
pub const ENV_NO_AUTO_SETUP: &str = "DEV_PRUNE_NO_AUTO_SETUP";

/// Environment variable that keeps the process off the network entirely — the release
/// check and the extension-download fallback alike. Set by the test suites, useful on
/// air-gapped machines; the durable per-user switch is
/// `devp config set update_check false`.
pub const ENV_OFFLINE: &str = "DEV_PRUNE_OFFLINE";

/// Environment variable that stops both install scripts from asking anything.
///
/// The scripts offer to migrate a copy another package manager owns, and `devp install
/// --channel installer` re-runs the script that made the offer. Without this the offer
/// would be made again by that inner run, to a user who has already answered it — the
/// same copy is still on PATH until the uninstall at the end. It is also the switch for
/// a provisioning script that wants the install and none of the conversation.
///
/// Read by `scripts/install.sh`, `scripts/install.ps1`, and set by
/// `src/commands/install.rs` on the child it spawns.
pub const ENV_NO_MIGRATE_PROMPT: &str = "DEV_PRUNE_NO_MIGRATE_PROMPT";

/// The install receipt, written beside the managed binary by whichever installer put it
/// there. See [`crate::receipt`].
///
/// Also written by `scripts/install.sh` and `scripts/install.ps1`, by hand, in their own
/// languages — which is why the field names have a test of their own.
pub const INSTALL_RECEIPT_FILE: &str = "install.json";

/// Set to any value to keep every full-screen view from opening, so the line-by-line
/// fallback runs instead.
///
/// For agents and wrappers that hold a real terminal — the terminal test alone cannot
/// tell them apart from a person, and a full-screen view waiting on a keypress from
/// something that will never send one is a hang.
pub const ENV_NO_TUI: &str = "DEV_PRUNE_NO_TUI";

/// Set to any value to leave the mouse alone in the full-screen views.
///
/// Mouse capture hands every click and drag to the program, which is what stops the
/// terminal from selecting text on its own: with it on, copying a path out of the
/// dashboard needs the terminal's bypass modifier (usually Shift). Someone who copies
/// paths more than they click rows sets this and keeps the keyboard-only views.
pub const ENV_NO_MOUSE: &str = "DEV_PRUNE_NO_MOUSE";

/// Two left clicks on the same row inside this many milliseconds make a double click.
///
/// Terminals report clicks, not double clicks, so the views time the pair themselves.
/// 400 ms is the figure desktop toolkits default to; shorter misses ordinary hands.
pub const DOUBLE_CLICK_MS: u64 = 400;

/// Rows the selection moves for one notch of the mouse wheel.
pub const WHEEL_ROWS: usize = 3;

/// Environment variable that overrides the `language` setting for one invocation.
///
/// What a script or a CI job sets when it wants output in a known language whatever the
/// machine is configured for. An unrecognised code falls back to [`DEFAULT_LANGUAGE`]
/// rather than failing, because this is read before the command runs and a typo in a
/// cosmetic setting should not stop a prune.
pub const ENV_LANGUAGE: &str = "DEV_PRUNE_LANG";

/// Windows environment variable that carries the *machine's* architecture when the
/// running process is emulated.
///
/// `std::env::consts::ARCH` is baked in at compile time and only ever describes the
/// binary. Windows sets this one under WOW64 and under ARM64 emulation, which is the
/// only way a 32-bit build can tell that it is running on a 64-bit machine.
/// `scripts/install.ps1` reads the same variable to choose which asset to download.
pub const ENV_NATIVE_ARCH: &str = "PROCESSOR_ARCHITEW6432";

/// Filename that, when present in a repo root, causes dev-prune to skip that repo entirely.
///
/// Create this file with: `touch ignore.devprune.json`
pub const DEVPRUNE_IGNORE_FILE: &str = "ignore.devprune.json";

/// Home-relative directory names that conventionally hold a developer's repositories.
///
/// Probed by name — existence is one `stat` each — when discovery has no registered
/// repository to work outwards from. Deliberately a list of conventions rather than a
/// walk of the home directory: `~` also contains `Library`, `AppData` and whatever a
/// cloud-sync client has decided to materialise, and none of that is anybody's code.
///
/// `Documents/GitHub` is GitHub Desktop's default, `source/repos` is Visual Studio's,
/// and `go/src` is the layout every pre-modules Go install still has.
pub const CODE_ROOT_NAMES: &[&str] = &[
    "Code",
    "code",
    "Projects",
    "projects",
    "Developer",
    "Development",
    "dev",
    "src",
    "repos",
    "git",
    "work",
    "workspace",
    "Documents/GitHub",
    "source/repos",
    "go/src",
];

/// Fewest path components a directory must have before discovery will scan it.
///
/// A repository cloned directly into the home directory has `~` as its parent, and
/// "scan the parent of every registered repository" would then mean walking the whole
/// home directory — every cache, every application-support tree, every cloud mount. The
/// depth floor is what stops one repository in the wrong place from turning a cheap
/// neighbourhood scan into a full-disk crawl.
pub const MIN_DISCOVERY_ROOT_DEPTH: usize = 2;

/// Default for whether the scheduled pass looks for unregistered repositories by itself.
///
/// On. The Git hook registers a repository the first time you commit in it, which leaves
/// out every repository you cloned and have not committed to — exactly the idle ones
/// worth pruning. Discovery is also the only way an assistant driving the tool learns
/// about repositories nobody has mentioned to it.
///
/// Safe to have on by default because discovery only *registers*. A newly registered
/// repository is still pruned only once it is idle past `idle_days`, only where a
/// lockfile proves every directory recoverable, and only after the safety invariants
/// pass — so the worst outcome of a wrong guess is a row in `devp status`.
pub const DEFAULT_AUTO_DISCOVER: bool = true;

/// Default timeout in seconds for lockfile enforcement / CLI commands (10 minutes).
pub const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 600;

/// Directory name pnpm gives a store it has to put on a volume of its own.
///
/// pnpm hardlinks its store into every `node_modules` it fills, and a hardlink cannot
/// cross a filesystem. A project on a filesystem that is not the home directory's
/// therefore gets a store at the root of *its* filesystem instead — `V:\\.pnpm-store` on
/// a second Windows drive, `/mnt/data/.pnpm-store` on Linux, `/Volumes/Work/.pnpm-store`
/// on macOS. `devp caches` looks for one on every volume that holds a registered
/// repository, because `pnpm store path` only ever answers for the volume it is run on.
pub const PNPM_VOLUME_STORE_DIR: &str = ".pnpm-store";

/// Timeout for the "where does your cache live?" queries `devp caches` makes.
///
/// Deliberately not `command_timeout_secs`. That ceiling is sized for `npm ci` and
/// `cargo metadata`; `npm config get cache` prints one line and returns. A query that
/// has not answered in five seconds is a broken installation, and the report is better
/// off falling back to the conventional path than waiting ten minutes for it.
pub const CACHE_QUERY_TIMEOUT_SECS: u64 = 5;

/// How many "where is your cache?" queries run at once.
///
/// Each one is a child process, and on Windows the package-manager shims are `.cmd` files
/// that start a whole interpreter: half a second to a second and a half apiece. Serial,
/// they were most of the wait on a machine with all of npm, pnpm, yarn and go installed.
/// The cap is well under the thread ceiling because the cost here is process start-up,
/// where more than a handful at once only makes each one slower.
pub const CACHE_QUERY_CONCURRENCY: usize = 6;

/// Seconds one item may take before the progress line says it is still working.
///
/// A multi-gigabyte cache with millions of files really does take a minute. Silence for
/// that long reads as a hang, and a hang is when people press Ctrl-C or kill the window.
pub const SLOW_ITEM_HINT_SECS: u64 = 10;

/// How often the live progress line is redrawn, in milliseconds.
pub const PROGRESS_POLL_MILLIS: u64 = 100;

/// Longest path, in characters, shown on the live progress line before the middle is
/// elided. Long enough to tell `go-build` from `pkg\mod`, short enough for an 80-column
/// terminal beside a spinner, a counter and the elapsed time.
pub const PROGRESS_PATH_MAX_CHARS: usize = 44;

/// Timeout for asking a container engine how much disk it is using.
///
/// Longer than [`CACHE_QUERY_TIMEOUT_SECS`], because `docker system df` is not a config
/// lookup: the daemon walks every image layer, container and build-cache record to
/// answer it, and on a store with hundreds of images that is genuinely a few seconds. A
/// daemon that is not running refuses in milliseconds either way, which is the case this
/// ceiling is not for.
pub const CONTAINER_QUERY_TIMEOUT_SECS: u64 = 20;

/// Timeout for one reclaim step of `devp caches clear <engine>`.
///
/// An order of magnitude above the query, because deleting is not measuring. `docker
/// image prune -a` on a 30 GB store unlinks tens of thousands of layer files, and on
/// Docker Desktop it does that inside a VM against a virtual disk. Ten minutes is not an
/// estimate of how long that takes; it is the point past which the daemon is stuck
/// rather than slow, and killing the step is better than a command that never returns.
pub const CONTAINER_PRUNE_TIMEOUT_SECS: u64 = 600;

/// Ceiling for one `devp caches clear` step.
///
/// Ten minutes, not the five seconds a query gets: `go clean -modcache` and deleting a
/// multi-gigabyte `~/.gradle/caches` are genuinely slow, and on Windows every file in a
/// module cache is read-only, so the delete is a chmod-and-unlink per file. A clear that
/// has not finished in ten minutes is wedged, and killing it leaves a partially emptied
/// cache the manager refills on its own.
pub const CACHE_CLEAR_TIMEOUT_SECS: u64 = 600;

/// Documentation URL for troubleshooting lockfile and pruning failures.
pub const TROUBLESHOOTING_URL: &str = "https://devprune.vkrishna04.me/docs/troubleshooting";
/// Name of the structured per-repository configuration file stored inside repo roots.
pub const PER_REPO_CONFIG_FILE: &str = ".devprune.json";

/// Name of the committed, team-wide half of a repository's configuration.
///
/// Same shape and same schema as [`PER_REPO_CONFIG_FILE`], and the opposite intent.
/// `.devprune.json` is written into `.git/info/exclude` so one person's answer stays one
/// person's; this one is meant to be `git add`-ed, so that "nobody prunes this
/// repository" is a fact a fresh clone already knows rather than something every
/// teammate has to be told. The `project.` prefix rather than a new extension is what
/// keeps one JSON schema covering both files.
pub const PROJECT_REPO_CONFIG_FILE: &str = "project.devprune.json";

/// The adapter name the declared-directory pass answers to.
///
/// Not a package manager and not in `get_all_adapters()`, but it appears in the same
/// column of the same report, so it needs the same kind of name — and `--only`,
/// `--skip` and `disabled_adapters` all match on that column. Naming it here is what
/// keeps the filter, the engine and the report agreeing on the spelling.
pub const DECLARED_ADAPTER_NAME: &str = "declared";

/// Directory names no adapter and no declaration may ever delete, wherever they sit.
///
/// `.remember` holds an agent's notes and the scripts that read them: nothing rebuilds
/// it from a lockfile, and a `__pycache__` or virtualenv found beneath it belongs to
/// those scripts. A user adds their own never-prune paths to `prunable.exclude` in
/// `.devprune.json`; this list is only the part that applies to everybody.
pub const PROTECTED_DIR_NAMES: &[&str] = &[".remember"];

/// The environment variables a tool lookup reads, and the extension list Windows uses when
/// `PATHEXT` is unset.
pub const ENV_PATH: &str = "PATH";
pub const ENV_PATHEXT: &str = "PATHEXT";
pub const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The Windows directory of app execution aliases, and the name prefix of the folder a
/// real Store Python installs beside its alias. The alias alone is a placeholder.
pub const WINDOWS_APPS_DIR: &str = "WindowsApps";
pub const STORE_PYTHON_PACKAGE_PREFIX: &str = "pythonsoftwarefoundation.python";

/// Public URL for the JSON Schema used by IDEs for .devprune.json IntelliSense.
pub const JSON_SCHEMA_URL: &str = "https://devprune.vkrishna04.me/schemas/v1/devprune.schema.json";

/// Directory under the user's home that marks a Claude Code installation.
///
/// Its presence is how the setup pass decides the machine has an agent to install the
/// skill for; the directory itself is only ever created by Claude Code.
pub const CLAUDE_HOME_DIR: &str = ".claude";

/// Subdirectory of an agent's home where Agent Skills live, one directory per skill.
pub const AGENT_SKILLS_SUBDIR: &str = "skills";

/// The skill's entry file, in the config directory and in every agent's skill directory.
pub const SKILL_FILE_NAME: &str = "SKILL.md";

/// What dev-prune last wrote into a skill directory: its version and each file's SHA-256.
///
/// It is how a later release tells a file it wrote (safe to remove once the layout drops
/// it) from one the user put there (never touched).
pub const SKILL_MANIFEST_FILENAME: &str = "skill-manifest.json";

/// Bumped only when a reader of the manifest would have to change.
pub const SKILL_MANIFEST_SCHEMA: u32 = 1;

/// Overrides the home directory used to find agent skill directories.
///
/// `dirs::home_dir` ignores `HOME` and `USERPROFILE` on Windows, so a test that wants an
/// agent root somewhere disposable has no other way to say so. Read nowhere else.
pub const ENV_HOME_OVERRIDE: &str = "DEV_PRUNE_HOME";

/// Marketplace identifier (`publisher.name`) of the VS Code extension, as understood
/// by `code --install-extension`.
pub const VSCODE_EXTENSION_ID: &str = "VKrishna04.dev-prune";

/// The WinGet package identifier, as published in `packaging/winget/` and in the
/// manifests submitted to microsoft/winget-pkgs. `devp update` and `devp uninstall` name
/// it back to the user, so a typo here sends someone to a command that does not resolve.
pub const WINGET_PACKAGE_ID: &str = "VKrishna04.dev-prune";

/// The Homebrew tap that carries the formula, as `brew tap` takes it. Not homebrew-core:
/// plain `brew install dev-prune` resolves there, and that has a notability bar this
/// project has not cleared. See `docs/DISTRIBUTION.md`.
pub const HOMEBREW_TAP: &str = "Life-Experimentalist/tap";

/// The Scoop bucket name and the repository behind it. `scoop bucket add` takes both,
/// and the name is what `scoop install` then resolves `dev-prune` against.
pub const SCOOP_BUCKET_NAME: &str = "life-experimentalist";
/// Repository URL for [`SCOOP_BUCKET_NAME`].
pub const SCOOP_BUCKET_URL: &str = "https://github.com/Life-Experimentalist/scoop-bucket";

/// Where a person can read about the extension before installing it.
///
/// The offer prints all three. The two registries carry the same build — the release
/// `.vsix` — but a machine that trusts one may not have the other, and someone who
/// wants to read the source before letting anything into their editor needs neither.
pub const VSCODE_MARKETPLACE_URL: &str =
    "https://marketplace.visualstudio.com/items?itemName=VKrishna04.dev-prune";
/// The Open VSX listing, which is what VSCodium, Cursor and Windsurf resolve against.
pub const OPENVSX_URL: &str = "https://open-vsx.org/extension/VKrishna04/dev-prune";

/// Name of the Windows Task Scheduler task the daemon registers.
pub const WINDOWS_TASK_NAME: &str = "DevPrune";
/// File name of the windowless scheduler binary — the same CLI built for the GUI
/// subsystem, the relationship `pythonw.exe` has to `python.exe`. A `[[bin]]` target, so
/// it ships in the Windows archives and `cargo install` places it; nothing generates it
/// on a user's machine.
pub const WINDOWS_WINDOWLESS_BIN: &str = "devpw.exe";
/// Marker file (in the config directory) recording that this machine's Task Scheduler
/// refused the sessionless (S4U) task registration, so setup keeps the console task
/// instead of retrying the upgrade on every pass.
///
/// Named for what the task *is* and not for what it is not: this value lands in the
/// binary's string table a few bytes from `devpw.exe`, and "devpw" next to "hidden" is
/// what a reviewer running `strings` reads first. Nothing here is concealed from
/// anyone — the task is listed in Task Scheduler under its own name and the marker is
/// an empty file in the config directory — so the vocabulary must not imply otherwise.
pub const SCHEDULER_WINDOWLESS_REFUSED_MARKER: &str = "scheduler-windowless-refused";

/// Marker recording that this machine's scheduler refused an update to the registered
/// definition (see `windows::apply_registration`). It holds the changes that were refused,
/// so the same request is not repeated on every pass while a different one (a new
/// interval, say) is still tried. Swept by the next explicit install.
pub const SCHEDULER_SYNC_REFUSED_MARKER: &str = "scheduler-sync-refused";

/// Scratch file a re-registration writes the patched task XML to, inside the config
/// directory. `schtasks /Create /XML` only reads from a file.
pub const SCHEDULER_PATCH_FILE: &str = "task-patch.xml";

/// The arguments the scheduled task runs the binary with. `--yes` because a scheduled
/// run has no console, so a prompt would read EOF and abort it.
pub const SCHEDULER_ARGUMENTS: &str = "run --yes --daemon";

/// What the registered background task, LaunchAgent and systemd units say they are.
///
/// No version number: the text is part of the definition that is compared for drift, so
/// a version in it would re-register on every upgrade. One line, with no angle brackets,
/// ampersands or double hyphens, because it is also written into a plist XML comment and
/// a systemd `Description=`.
pub const SCHEDULER_DESCRIPTION: &str = "Removes dependency folders from Git repositories \
    you have not used for a while, when a lockfile can rebuild them. Installed by \
    dev-prune. To change how often it runs, use devp config set check_interval_days. To \
    remove it, use devp daemon uninstall.";

/// The `Author` recorded on the Windows task.
pub const SCHEDULER_AUTHOR: &str = "dev-prune";

/// Label of the macOS LaunchAgent the daemon registers (also names its plist file).
pub const MACOS_LAUNCHD_LABEL: &str = "com.devprune.daemon";

/// Where `devp skill --agent cursor` writes the per-repository rules.
pub const CURSOR_RULES_FILE: &str = ".cursor/rules/dev-prune.mdc";

/// Where `devp skill --agent windsurf` writes the per-repository rules.
pub const WINDSURF_RULES_FILE: &str = ".windsurf/rules/dev-prune.md";

/// Where `devp skill --agent antigravity` writes the per-repository rules —
/// Antigravity (Google) reads workspace rules from `.agent/rules/`.
pub const ANTIGRAVITY_RULES_FILE: &str = ".agent/rules/dev-prune.md";

/// Where `devp skill --agent cline` writes its rules (Cline reads every file in the
/// `.clinerules/` directory).
pub const CLINE_RULES_FILE: &str = ".clinerules/dev-prune.md";

/// Where `devp skill --agent agents-md` writes its marked block — the cross-tool
/// convention read by Codex, Jules, Amp, Antigravity and others.
pub const AGENTS_MD_FILE: &str = "AGENTS.md";

/// Where `devp skill --agent roo` writes its rules (Roo Code reads every file in
/// `.roo/rules/`).
pub const ROO_RULES_FILE: &str = ".roo/rules/dev-prune.md";

/// Where `devp skill --agent kilocode` writes its rules (Kilo Code reads every file in
/// `.kilocode/rules/`).
pub const KILOCODE_RULES_FILE: &str = ".kilocode/rules/dev-prune.md";

/// Where `devp skill --agent continue` writes its rules (Continue reads every file in
/// `.continue/rules/`).
pub const CONTINUE_RULES_FILE: &str = ".continue/rules/dev-prune.md";

/// Where `devp skill --agent amazon-q` writes its rules (Amazon Q Developer reads every
/// file in `.amazonq/rules/`).
pub const AMAZON_Q_RULES_FILE: &str = ".amazonq/rules/dev-prune.md";

/// Where `devp skill --agent kiro` writes its rules (Kiro reads every file in
/// `.kiro/steering/`).
pub const KIRO_STEERING_FILE: &str = ".kiro/steering/dev-prune.md";

/// Where `devp skill --agent trae` writes its rules (Trae reads every file in
/// `.trae/rules/`).
pub const TRAE_RULES_FILE: &str = ".trae/rules/dev-prune.md";

/// The shared file `devp skill --agent junie` owns a marked block inside — JetBrains
/// Junie reads one guidelines file, not a directory.
pub const JUNIE_GUIDELINES_FILE: &str = ".junie/guidelines.md";

/// The shared file `devp skill --agent gemini` owns a marked block inside — the Gemini
/// CLI reads one context file per repository.
pub const GEMINI_MD_FILE: &str = "GEMINI.md";

/// The shared file `devp skill --agent zed` owns a marked block inside. Zed reads
/// `.rules` ahead of every other convention, so a repository that also has an
/// `AGENTS.md` still needs this one.
pub const ZED_RULES_FILE: &str = ".rules";

/// The shared file `devp skill --agent aider` owns a marked block inside. Aider is the
/// one target that does not read its file on its own: `CONVENTIONS.md` is loaded only
/// by `aider --read CONVENTIONS.md` or a `read: CONVENTIONS.md` line in
/// `.aider.conf.yml`, which is why writing it prints that instruction.
pub const AIDER_CONVENTIONS_FILE: &str = "CONVENTIONS.md";

/// The shared file `devp skill --agent copilot` owns a marked block inside.
pub const COPILOT_INSTRUCTIONS_FILE: &str = ".github/copilot-instructions.md";

/// Markers around the block in [`COPILOT_INSTRUCTIONS_FILE`] that dev-prune manages.
/// Everything outside them belongs to the user and is never touched.
pub const RULES_BLOCK_START: &str = "<!-- dev-prune:rules:start -->";
pub const RULES_BLOCK_END: &str = "<!-- dev-prune:rules:end -->";

/// Windows clipboard command that `devp skill --copy` shells out to. Also reachable
/// from WSL, since `clip.exe` sits on PATH there too.
pub const CLIPBOARD_COMMAND_WINDOWS: &str = "clip.exe";

/// macOS clipboard command that `devp skill --copy` shells out to.
pub const CLIPBOARD_COMMAND_MACOS: &str = "pbcopy";

/// Linux clipboard commands `devp skill --copy` tries in order, before falling back to
/// [`CLIPBOARD_COMMAND_WINDOWS`] for WSL. Each pairs the binary with the arguments that
/// target the clipboard proper rather than the X11 primary-selection buffer.
pub const CLIPBOARD_COMMANDS_LINUX: &[(&str, &[&str])] = &[
    ("wl-copy", &[]),
    ("xclip", &["-selection", "clipboard"]),
    ("xsel", &["--clipboard", "--input"]),
];

/// The phrase Git uses when it refuses a working tree owned by another account.
///
/// Matched against Git's own stderr rather than parsed: the message is twelve lines
/// long, ten of which are identical for every repository refused, and `devp run`
/// groups every repository sharing this cause under one explanation and one fix
/// instead of reprinting those ten lines per repository.
pub const GIT_DUBIOUS_OWNERSHIP: &str = "detected dubious ownership";

/// The phrase Git uses when the path it was pointed at is not a working tree at all.
///
/// Same reasoning as [`GIT_DUBIOUS_OWNERSHIP`]: one cause, one fix, one paragraph.
pub const GIT_NOT_A_REPOSITORY: &str = "not a git repository";

/// Output directory graphify writes at the root of the folder it was pointed at, per
/// its own `SKILL.md`. There is no lockfile that proves it can be rebuilt: doing so
/// re-runs every extraction pass, LLM calls included, so this is reported under "Tools"
/// and never a prune candidate.
pub const GRAPHIFY_OUTPUT_DIR: &str = "graphify-out";

/// Output directory understand-anything writes at the root of the project it scanned
/// (`UA_DIR` in its own `persistence/index.ts`). Same reasoning as
/// [`GRAPHIFY_OUTPUT_DIR`]: rebuilding it costs LLM calls, so it is reported, not pruned.
pub const UNDERSTAND_ANYTHING_DIR: &str = ".understand-anything";

/// A repository's scan counts as slow after this many seconds, and the status bar then
/// says what is happening instead of leaving a bare path on screen.
pub const SCAN_SLOW_REPO_SECS: u64 = 10;

/// Longest repository path shown on the status progress line, in characters. The bar
/// itself takes about 45 columns, so this keeps the line inside an 80-column terminal.
pub const SCAN_BAR_PATH_CHARS: usize = 28;

/// Appended to the progress line for a repository that is taking a long time.
pub const SCAN_SLOW_HINT: &str = "large repo, read-only scan";

/// How long one read-only `git` call may run before it is killed, in seconds.
///
/// Protection against a stalled child, not a scan timeout: a `git` blocked on a hung
/// network drive or a locked index never exits, and with it the whole pass (and, on
/// Windows, every later scheduled run, which `IgnoreNew` skips while one is running).
/// A scan of any length is made of many calls that each finish in milliseconds, so a
/// generous ceiling on one call never cuts off a scan that is making progress.
pub const GIT_STALL_CEILING_SECS: u64 = 120;

/// How long a registry entry must have been missing, in days, before the registry drops it.
///
/// An unplugged drive and a deleted clone look the same from the path alone, so the
/// first sight of a missing path only starts a clock. Thirty days is long enough that a
/// laptop left in a drawer, or a project parked over a holiday, never loses its history.
pub const MISSING_ENTRY_GRACE_DAYS: i64 = 30;

/// How long a deleted linked worktree stays listed once Git itself has stopped listing
/// it. `git worktree remove` is a deliberate act, so a month of "Path missing" is only
/// noise; a day still covers a tool that removes a worktree and puts it straight back.
pub const REMOVED_WORKTREE_GRACE_DAYS: i64 = 1;

/// Where a repository's Git directory keeps one record per linked worktree.
pub const GIT_WORKTREES_DIR: &str = "worktrees";
/// The file in a worktree record that names the worktree's `.git` pointer.
pub const GIT_WORKTREE_GITDIR_FILE: &str = "gitdir";
/// The file that marks a private Git directory as a worktree's. A submodule's has none.
pub const GIT_WORKTREE_COMMONDIR_FILE: &str = "commondir";
/// Present in every Git directory that can be read.
pub const GIT_HEAD_FILE: &str = "HEAD";

/// The most threads used to check whether registered paths still exist.
///
/// One per volume, because a stat on an unreachable share can block for many seconds and
/// should not hold up paths on a healthy drive.
pub const EXISTENCE_CHECK_MAX_THREADS: usize = 8;

/// Directories under which each child is its own mount on Unix (`/mnt/usb`, `/media/disk`,
/// `/Volumes/Backup`). A registered path below one belongs to that mount, so an unplugged
/// disk is recognised as an absent volume and not as a deleted directory.
pub const UNIX_MOUNT_PARENTS: &[&str] = &["mnt", "media", "Volumes"];

/// The kernel's table of the current process's mounts. Readable by any user.
pub const LINUX_MOUNTINFO_PATH: &str = "/proc/self/mountinfo";

/// Where udev links each filesystem UUID to the block device that holds it.
pub const LINUX_BY_UUID_DIR: &str = "/dev/disk/by-uuid";

/// Where udev links each filesystem label to its block device. Display only.
pub const LINUX_BY_LABEL_DIR: &str = "/dev/disk/by-label";

/// `diskutil`, by absolute path so a directory earlier on `PATH` cannot stand in for it.
pub const MACOS_DISKUTIL_PATH: &str = "/usr/sbin/diskutil";

/// Where macOS mounts every external volume.
pub const MACOS_VOLUMES_DIR: &str = "/Volumes";

/// The longest one `diskutil info` call may take, in seconds.
///
/// A healthy answer takes well under a second. This is a ceiling on a stalled disk
/// subsystem so one hung query cannot wedge a pass, and it is far below
/// [`GIT_STALL_CEILING_SECS`] because nothing here waits on the network.
pub const VOLUME_QUERY_CEILING_SECS: u64 = 10;

/// How long, in seconds, a macOS `diskutil` answer is reused while the volume's device
/// number and creation time are unchanged.
///
/// Spawning `diskutil` costs tens of milliseconds, which is too much to pay per
/// repository. The device number and the root directory's creation time are two `stat`
/// calls and change when the disk is swapped, so the answer is reused for this long and
/// then asked for again.
pub const MACOS_VOLUME_CACHE_SECS: u64 = 30;

/// The login name on Unix, which desktop environments put in the mount path of a
/// removable disk (`/media/<user>/<label>`).
pub const USER_ENV_VAR: &str = "USER";

/// The fallback for [`USER_ENV_VAR`] in sessions that only set `LOGNAME`.
pub const LOGNAME_ENV_VAR: &str = "LOGNAME";

/// The UNC server names under which Windows exposes a WSL distribution's files
/// (`\wsl$\Ubuntu\...`, and `\wsl.localhost\Ubuntu\...` on newer builds).
///
/// A Windows `devp` treats these as another machine's disk: it never registers, scans or
/// prunes under them, because walking a distribution through the 9P bridge is slow, wakes
/// the distribution, and sees Linux permissions and symlinks through a translation layer.
/// Compared case-insensitively.
pub const WSL_UNC_HOSTS: &[&str] = &["wsl$", "wsl.localhost"];

/// The one line printed for anything under [`WSL_UNC_HOSTS`].
pub const WSL_SKIP_NOTE: &str = "inside WSL, install devp in the distribution";

/// How long, in seconds, one copy of devp is given to answer `--version` while `devp
/// installs` and `devp doctor` look for other installs.
///
/// A copy that hangs (an antivirus scan holding the file, a half-written binary) must not
/// stall a read-only listing; it is shown with its version unknown instead.
pub const VERSION_QUERY_CEILING_SECS: u64 = 10;

/// How long, in seconds, a package manager is given to uninstall devp during `devp
/// installs clean`.
///
/// Much longer than a version query: `cargo uninstall` and `brew uninstall` can legitimately
/// take a while on a slow disk. The ceiling only exists so a manager waiting on a prompt
/// nobody can answer ends the step instead of the whole cleanup.
pub const MANAGER_UNINSTALL_CEILING_SECS: u64 = 300;

/// The two names every install of devp carries.
pub const BIN_NAME_LONG: &str = "dev-prune";
pub const BIN_NAME_SHORT: &str = "devp";

/// What `devp installs` can and cannot find, said wherever the command is described.
///
/// The search is a fixed list of places, not a scan of the disk, so a copy somebody put
/// in an unlisted folder that is also on no PATH is invisible. Saying so is part of the
/// feature: "no other copies" would otherwise read as a guarantee.
pub const INSTALLS_SEARCH_LIMIT_NOTE: &str = "devp looks in every PATH folder and in the folders \
     the install script, cargo, Homebrew, Scoop, WinGet, npm, pnpm, yarn, bun, pip, pipx and \
     uv use. A copy placed by hand in any other folder that is not on PATH cannot be found.";

/// What the scheduler did, in plain lines, in the config directory.
pub const SCHEDULER_LOG_FILENAME: &str = "scheduler.log";
/// The log before the current one. One generation is kept.
pub const SCHEDULER_LOG_ROTATED_FILENAME: &str = "scheduler.log.1";
/// Where the log rotates. A daily pass over a hundred repositories writes a few tens of
/// kilobytes, so this holds days of passes without ever mattering on a full disk.
pub const SCHEDULER_LOG_MAX_BYTES: u64 = 512 * 1024;
/// The most recent scheduled pass, per repository.
pub const LAST_SCHEDULED_PASS_FILENAME: &str = "last-scheduled-pass.json";
/// How much of one failure is kept: the command that failed and the end of its output.
pub const SCHEDULER_REASON_MAX_CHARS: usize = 2000;

/// What replaces a credential in anything the scheduler writes down.
pub const REDACTED: &str = "[redacted]";
/// Authentication schemes whose next word is the credential.
pub const SECRET_SCHEMES: &[&str] = &["bearer", "basic"];
pub const SECRET_HEADER: &str = "authorization:";
/// Setting names whose value is a credential, lowercase.
pub const SECRET_KEYS: &[&str] = &[
    "_authtoken",
    "_auth",
    "_password",
    "password",
    "passwd",
    "token",
    "secret",
    "apikey",
    "api_key",
];
/// How issuers start the tokens they hand out.
pub const SECRET_PREFIXES: &[&str] = &[
    "npm_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "pypi-",
];
/// How many characters must follow a prefix before it reads as a token: `npm_config_…`
/// is an environment variable, not a secret.
pub const SECRET_MIN_BODY: usize = 16;
/// How many failed repositories `doctor` and `daemon status` name before counting.
pub const FAILURES_LISTED: usize = 5;

/// Prefix of the scratch file long output is collected in before the pager opens it.
/// Created in the temp directory, and gone as soon as the pager closes (Windows deletes it
/// on close, Unix unlinks it at once) so a crash leaves nothing behind.
pub const PAGER_SCRATCH_PREFIX: &str = "devp-page-";

/// Said under the machine rows of the trust report, so the two marks explain themselves.
/// `*` replaced `!`, which read as something having gone wrong when it meant a choice.
pub const TRUST_LEGEND: &str = "✓ working or safe   * you changed this: dev-prune may do more";

/// Whose account a repository Git refuses on ownership belongs to, as a person would say
/// it. "Usually" because only the mismatch is known, not whose the other account was.
#[cfg(windows)]
pub const GIT_OTHER_ACCOUNT: &str =
    "another Windows account, usually your old one from before a reset or a new laptop";
#[cfg(not(windows))]
pub const GIT_OTHER_ACCOUNT: &str =
    "another user account, usually one from before a reinstall or a new machine";

/// What saying yes to the ownership question does, shown under the list it applies to.
pub const GIT_OWNERSHIP_EFFECT: &str = "Saying yes adds only the folders listed above to git's \
     global `safe.directory` list. It affects every tool on this machine that uses Git, not only \
     dev-prune. Nothing inside the folders changes.";

/// How to take one of those entries back.
pub const GIT_OWNERSHIP_UNDO: &str =
    "Undo one with:  git config --global --unset-all safe.directory <path>";

/// The command that shows the refused repositories and asks about them.
pub const FIX_OWNERSHIP_COMMAND: &str = "devp trust --fix-ownership";

/// The same without the question, for a caller that has already put it to the user.
pub const FIX_OWNERSHIP_YES_COMMAND: &str = "devp trust --fix-ownership --yes";

/// Marker file in the config directory recording that the star line has had its one turn
/// on this machine.
pub const STAR_MARKER: &str = "star-suggested";

/// The one time dev-prune asks for anything, printed in front of [`REPO_URL`].
pub const STAR_SUGGESTION: &str =
    "If dev-prune was useful, a star on GitHub helps other people find it:";

/// A package manager's caches past this many gibibytes, with no `cache_max_gb` entry over
/// them, are worth telling somebody about.
pub const LARGE_UNCAPPED_CACHE_GIB: u64 = 20;

/// Shown on the suggestions screen when detection had no repository to look at.
pub const NOTHING_TO_DETECT: &str = "No repositories are registered yet, so no build tool \
is switched on. Space turns one on; `devp config recommended --detected` adds the ones \
your repositories use once they are registered.";

/// The credit's address as [`ATTRIBUTION_LINE`] spells it, so the part of the line that
/// is an address can be found again and linked.
pub const ATTRIBUTION_REPO: &str = "github.com/Life-Experimentalist/dev-prune";

/// The author's page, reached through a relay on the project site so this address keeps
/// working if the portfolio itself ever moves. The relay is `site/public/portfolio/`.
pub const PORTFOLIO_URL: &str = "https://devprune.vkrishna04.me/portfolio/";

/// The crate's page on crates.io.
pub const CRATES_URL: &str = "https://crates.io/crates/dev-prune";

/// The package's page on PyPI.
pub const PYPI_URL: &str = "https://pypi.org/project/dev-prune/";

/// The package's page on npm.
pub const NPM_URL: &str = "https://www.npmjs.com/package/dev-prune";

/// The repository behind [`HOMEBREW_TAP`], which `brew tap` expects to be called
/// `homebrew-tap`.
pub const HOMEBREW_TAP_URL: &str = "https://github.com/Life-Experimentalist/homebrew-tap";

/// Where one release's notes live. The tag is this, then the version.
pub const RELEASE_NOTES_URL_PREFIX: &str =
    "https://github.com/Life-Experimentalist/dev-prune/releases/tag/v";

/// The label of the declaration screen's row that links the repository to star it.
pub const STAR_ROW_LABEL: &str = "Star it on GitHub";

/// How many of this version's changelog headlines the declaration screen shows.
pub const HIGHLIGHTS_SHOWN: usize = 5;

/// When set, `0` turns terminal hyperlinks off and anything else turns them on, whatever
/// the terminal reports. For a terminal that draws links without saying so, or one that
/// says so and prints the raw sequence.
pub const ENV_FORCE_HYPERLINK: &str = "FORCE_HYPERLINK";

/// Variables that only a terminal that draws OSC 8 hyperlinks sets: Windows Terminal,
/// kitty, Konsole and DomTerm.
pub const HYPERLINK_TERMINAL_MARKERS: &[&str] = &[
    "WT_SESSION",
    "KITTY_WINDOW_ID",
    "KONSOLE_VERSION",
    "DOMTERM",
];

/// `TERM_PROGRAM` values of terminals that draw OSC 8 hyperlinks.
pub const HYPERLINK_TERM_PROGRAMS: &[&str] =
    &["iTerm.app", "WezTerm", "vscode", "ghostty", "Hyper"];

/// How long a wait may last before it is announced, in milliseconds. Shorter work stays
/// quiet; anything past about half a second starts to look stuck.
pub const WAITING_DELAY_MILLIS: u64 = 400;

/// The file that makes a directory a PlatformIO project, and the only thing the
/// PlatformIO adapter detects on.
pub const PLATFORMIO_CONFIG: &str = "platformio.ini";

/// PlatformIO's default compiler output, one directory per environment inside it.
pub const PLATFORMIO_BUILD_DIR: &str = ".pio/build";

/// PlatformIO's default per-environment library install directory, filled from `lib_deps`.
pub const PLATFORMIO_LIBDEPS_DIR: &str = ".pio/libdeps";

/// The `platformio.ini` option that lists the libraries to install. Without it a
/// `.pio/libdeps` directory holds nothing the configuration can recreate.
pub const PLATFORMIO_LIB_DEPS_KEY: &str = "lib_deps";
