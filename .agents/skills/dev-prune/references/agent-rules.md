# Editor rules files and onboarding prompts

Open this when the user wants an editor or agent in a repository to know about dev-prune.

## Command map

| The user wants | Run |
| :--- | :--- |
| "give my editor's agent the rules" | `devp skill --agent <editor>`, writes the per-repository rules file that editor reads. Own file: `cursor`, `windsurf`, `antigravity`, `cline`, `roo`, `kilocode`, `continue`, `amazon-q`, `kiro`, `trae`. Marked block inside a shared file: `agents-md` (`AGENTS.md`, Codex, Jules, Amp, OpenCode), `copilot`, `gemini`, `junie`, `zed`, `aider` (`CONVENTIONS.md`, which Aider reads only once `read: CONVENTIONS.md` is in `.aider.conf.yml` or `--read CONVENTIONS.md` is passed, the command says so after writing it). `devp skill --help` lists the exact paths. This list is fixed on purpose: for anything else, `devp skill --rules-file <path>` upserts the same marked block into a path you name, so a new, renamed or unlisted editor never waits on a release. Not sure which editors are here? Plain `devp skill` ends with a detection report, every editor whose traces are on the machine (home-directory footprint, installed VS Code-family extension) or in the repository, whether its rules here are current, stale or missing, and the command that writes them; the report is read-only. `devp skill --detected`, from the repository root, writes rules for everything on it in one pass |
| "just give me the prompt, nothing else" / "copy the onboarding text" | `devp skill --prompt <workspace\|agent>` prints one onboarding prompt bare, with no header or fence, and writes nothing; add `--copy` to send it straight to the clipboard instead of stdout |
