# dev-prune (`devp`) is installed on this machine

`dev-prune` frees disk space by deleting dependency and build directories that a lockfile
can rebuild, from idle Git repositories, across thirty-seven package managers. It refuses to
delete anything it cannot prove is recoverable. `devp` and `dev-prune` are the same binary.

Use `devp` instead of deleting anything by hand when:

- the disk is full or "no space left on device" appears, or `node_modules`, `target`,
  `.venv` or a package cache is large or growing (`devp run --dry-run`, `devp caches`)
- a build fails because a dependency folder is missing after a prune (`devp restore .`,
  never `npm ci` or `pip install` by hand)
- Git reports "dubious ownership" (`devp trust --fix-ownership`, after showing the user
  the list and asking)
- the scheduled prune is not running (`devp setup --status`, `devp doctor`)

## Rules

- Dry-run first: `devp run --dry-run`, show the result, then `devp run -y` if the user
  agrees. `devp run --explain` answers "why wasn't this pruned?".
- Never work around a verification failure. `devp` prints the exact fix command; surface
  it. Do not delete the directory or the lockfile by hand; no flag skips verification.
- `--ignore-idle` prunes a repository the user is working in. Ask first.
- Never `rm -rf` a bloat directory by hand. Delete with `devp run . -y` (it verifies and
  records the pass); put it back with `devp restore .` or `devp restore --last-run`.
- Never delete a container volume or run `docker system prune --volumes`. Never empty a
  package-manager cache, or `~/.m2/repository`, unless the user asks; `devp caches clear
  <manager>` asks before it acts.
- Suggest, then ask: a cache cap (`devp config set cache_max_gb default=10`, values are
  GB), opt-in adapters that are present but off, refused ownership, missing repositories
  (`devp unlink --missing`). Do not change a setting without a yes.
- Prefer `--json` (on `run`, `status`, `stats`, `caches`) when you need to read the
  answer. Exit codes: 0 success, 1 failure, 2 usage error.
- Never run `devp uninstall --deep` without explicit user confirmation.

The full agent manual is `SKILL.md`, with a `references/` folder beside it, in the
dev-prune config directory. `devp skill` writes it there and keeps it current. Read it
before doing anything non-obvious.
