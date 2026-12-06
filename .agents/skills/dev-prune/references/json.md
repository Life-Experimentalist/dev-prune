# Machine-readable output

Prefer this over parsing the human report.

`devp run --json`, `devp status --json`, `devp stats --json`, `devp history --json`,
`devp scores --json`, `devp caches --json` and `devp trust --json` each
emit **one** JSON document on stdout and nothing else; warnings go to stderr. `--json`
implies non-interactive, so it never blocks on a prompt. `status --json` and
`stats --json` change nothing at all, not even the registry file. (When a human runs
`--json` in a real terminal the document is also copied to their clipboard, with a
dimmed stderr note, piped output, the way you consume it, never triggers this.)

```bash
devp status --json          # what exists, what is reclaimable, are the integrations up
devp status --top 10 --json # the same, trimmed to the ten biggest, totals still cover all
devp stats --json           # what has already been reclaimed, and by which repositories
                            # .lifetime.cache_bytes_freed and .container_bytes_freed are
                            # `caches clear`, counted apart and never added in
devp run --dry-run --json   # what a pass would do, with exact byte counts
devp run -y --json          # do it
devp caches --json          # every package-manager cache, sized, largest first;
                            # each row carries .volume, the drive it sits on;
                            # no progress text, only the document, on stdout
                            # (on a terminal without --json it shows the cache being
                            # measured and a still-working hint after ten seconds)
devp caches --volume V: --json  # only that drive; .summary.volume says which, and
                            # `containers` is absent because it belongs to no drive
devp caches containers --json  # what every installed engine holds; carries no prune command
devp caches clear docker --dry-run --json  # the commands it would run, and the estimate;
                            # .summary.volumes_untouched is always true
devp trust --json           # what the tool guarantees, what this machine has switched on, and the SHA-256 of every binary it owns
devp status --drift --json  # unrecorded packages per environment, with the record command
devp history --json         # every recorded pass: trigger, argv, and each directory removed
devp history --pass 1 --json  # just the most recent one, still numbered `pass: 1`
devp scores --json          # leaderboard of top 3 single-repo cleanups and top 3 total runs
```

`stats` reports history, `status` reports opportunity, reach for `stats` when the user
asks what dev-prune *has* done and `status` when they ask what it *could* do. On a machine
upgraded from 1.0.0 the per-repository figures and the pass list in `stats` start empty
while the lifetime total does not; the document's `history_starts_at` field says so, so
report the gap rather than reading it as "nothing was ever pruned".

`by_manager` and `by_trigger` are bounded by `detail_starts_at` (1.17.0) instead, because
they are summed from the prune log. Each carries its own `passes_not_counted`, and the two
are different numbers on purpose, quote the one belonging to the section you are quoting
from. `by_manager` covers pruning only: cache and container clears are not passes and are
not in it, so it will not add up to `lifetime.bytes_freed` and should never be presented
as if it should.

`history` is `stats` with the receipts. `stats` says ten passes freed 27 GiB; `history`
says which pass, what started it, the exact command line, and every directory it took.
Reach for it whenever a question is about a *particular* deletion rather than a total,
"what happened to this project's `node_modules`", "did the daemon run last night", "which
of my repositories does the scheduled pass keep hitting". In `--json`, branch on `detail`:
`false` means the pass predates 1.17.0 and only its four totals were ever recorded, so a
missing `removed` there is a gap in the record and not a pass that deleted nothing.
`detail_starts_at` names the release the per-directory log begins in. Match on `argv` when
you are looking for a flag; print `command_line` when you are showing the user.

`devp status` sizes every dependency tree in every registered repository, so on a large
registry it takes several seconds even though it is a pure read. Prefer `--top N` when
the user only wants the worst offenders.

Every document carries `schema`, an integer that increases **only** when a consumer would
have to change: a field removed, renamed, or given a new meaning. Adding a field does not
bump it, parse permissively and ignore what you do not recognise. It is `1` today.

The fields worth reading first:

| Path | Use it for |
| :--- | :--- |
| `summary.errors` (run) | "did anything go wrong", the whole answer, in one integer (counts `lockfile_error`, `activity_check_error`, `delete_error` and `config_error`) |
| `results[].status` | `pruned`, `skipped_dry_run`, `skipped_active`, `skipped_adapter_window`, `skipped_symlink`, `skipped_declaration`, `skipped_nested_repo`, `skipped_drive`, `ignored`, `no_bloat`, `disabled`, `path_missing`, `not_a_repo`, `lockfile_error`, `activity_check_error`, `delete_error`, `config_error` |
| `results[].message` | the failure detail, present on the four error statuses, on `skipped_symlink`, where it names the link, on `skipped_declaration`, where it says why the declaration was refused, on `skipped_nested_repo`, where it names the git repository found inside the directory, and on `skipped_drive`, where it says the repository's drive changed or is not connected (a skip, not an error) |
| `results[].fix_command` | present only on `lockfile_error`, and only when the fix is one mechanical command you may run unattended |
| `repositories[].state` (status) | `candidate`, `active`, `ignored`, `no_bloat`, `path_missing`, `config_error` |
| `repositories[].error` | the parse failure, present only on `config_error` |
| `repositories[].state` = `untrusted_owner` (status) | Git refuses the folder because another account owns it. `why_not_candidate` says so and names `devp trust --fix-ownership`, which you offer after showing the list and never run unasked |
| `repositories[].why_not_candidate` (status) | a sentence when a prune would leave the repository alone, `null` for a candidate. Quote it for "why isn't it cleaning this" |
| `repositories[].restore_command` (status) | the command that puts its dependencies back, `null` when there is nothing to put back |
| `repositories[].identity`, `.volume{id,label}`, `.missing_since` (status) | root-commit identity (`null` before 1.4.0), the drive it was last seen on, and when its path went missing (RFC 3339, `null` while present) |
| `repositories[].lockfiles[]`, `.commits_per_week`, `.largest[]` (status) | lockfiles found per adapter (`adapter`, `files`), 26 weekly commit counts oldest first (`null` if Git would not read the history), and the biggest packages inside the bloat (`name`, `bytes`) |
| `last_scheduled_pass` (status) | the last unattended pass: `state` (`running`, `finished`, `failed`, `skipped`), `started_at`, `finished_at`, `message`, `devp_version`, `bytes_freed` and `repositories[]` with `path`, `directory`, `adapter`, `outcome` (`pruned`, `skipped`, `failed`) and `reason`. Absent until one has been recorded; a manual run never writes it |
| `git_ownership` (run) | `paths`, `fix_command` and `needs_consent` (always `true`) for repositories Git will not read. Show `paths` and ask before running `fix_command` |
| `inactive[]` / `totals.inactive_repositories` (status) | repositories on a drive that is not connected (`path`, `drive`). They are not in `repositories[]` and not in any other total, were not examined, and are never pruned or dropped; they return on their own with the drive. Tell the user the drive is unplugged rather than that anything is wrong |
| `totals.reclaimable_bytes` | the number to quote back to the user |
| `totals.restore_estimate` / `repositories[].restore_estimate_secs` | how long putting it back would take, from restores timed on *this* machine, `null` until there is one. Never quote it as a whole answer unless `covered_bytes` equals `totals.reclaimable_bytes` |
| `results[].shared_bytes` / `directories[].shared_bytes` | bytes hardlinked into a pnpm/bun store and therefore excluded from `bytes`, if the user asks why the figure is smaller than the folder size, this is the answer |
| `summary.total_bytes` (caches) | every package-manager cache added up; `caches[].clear_command` is what the *user* runs, never you |
| `caches[].volume` / `summary.volume` (caches) | the drive or filesystem a cache sits on (`V:\` on Windows, a mount point elsewhere), group by it rather than re-deriving a mount table from `path`. Absent where dev-prune cannot tell. `summary.volume` appears only under `--volume`, and its presence means every figure in the document describes one drive rather than the machine |
| `caches[].partial` (caches clear) | `true` when a clear failed after freeing space: the row has an `error`, `cleared` is `false`, and `freed_bytes` is above zero. Report both the space that came back and that the clear did not finish. Such a row counts in `summary.failed`, and the exit code is `1` |
| `summary.freed_bytes` (caches clear, engine) | `system df` before minus after, never the sum of `steps[]`. Layers are shared, so those add up to more than the disk ever held |
| `containers[]` (caches) / `engines[]` (caches containers) | what each container engine holds. **Never added to `summary.total_bytes`**, that figure answers "what could `devp caches clear` free", and none of this is that. An engine with `available: false` carries `reason` and *no* size keys: absent is not zero, so do not report 0 GB when dev-prune could not find out |
| `repositories[].tools` (status) | graphify's `graphify-out/` and understand-anything's `.understand-anything/` at the repository root, each with a `name`, `path` and `bytes`. **Never added to `reclaimable_bytes`** and never a `run` candidate: neither has a lockfile proving it can be rebuilt without re-running the tool's own extraction passes, LLM calls included. Report the size; never suggest deleting it |

`status` tags and `state` tags are separate vocabularies: the first is what a pass *did*,
the second is why a repository *is or is not* a candidate. Both are stable and lowercase
snake_case; the human wording above them is not, so never match on it.

## Narrowing a pass

| Flag | Effect |
| :--- | :--- |
| `--only npm,pnpm` | act on these package managers alone; an unknown name is an error, not a silent no-op |
| `--skip cargo` | leave these alone, the usual way to keep a slow `cargo build` out of a pass |
| `--min-size 100` | ignore anything under 100 MiB for this run, overriding `min_size_mb` |
