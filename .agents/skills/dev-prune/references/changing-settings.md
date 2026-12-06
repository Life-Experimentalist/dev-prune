# Changing settings for the user

Open this before you change any setting on the user's behalf.

Use `devp config set <key> <value>` and `devp config show`. Both are one-shot, both
print what they did, and neither waits for a keypress.

**Never run `devp config wizard`.** It opens a full-screen configurator for a person to
drive, and an agent holding a pty passes every terminal check it makes while never
sending the keypress it waits for. If something must run it anyway, `--no-tui` or
`DEV_PRUNE_NO_TUI=1` gets the line-by-line form instead, but `config set` is the
right answer, because it does not need a terminal at all.

There is a second reason, and it is the more important one. The configurator's first
screen is a **declaration**: what dev-prune is, who published it, the channels a real
copy comes from, the guarantees the code enforces, and the Apache-2.0 terms the whole
thing is offered under. It is shown **once**, and running the configurator marks it as
seen. An agent that opens it therefore spends the one screen that exists so a human can
decide whether to trust this tool, and the human never gets it. Do not consume it on
their behalf.

`devp trust` and `devp trust --json` report the same facts, read-only, as often as you
like. Use those. If the user has never run dev-prune interactively, say so and let them
run `devp config wizard` themselves rather than doing it for them. Tell them it is one
key: **holding `Enter` walks the whole configurator**, taking the recommended answer on
every row and landing on a summary that needs one more `Enter` to save, or `a` takes
the rest in one keystroke. Nothing is written until that final `Enter`, and
`allow_manifest_rewrite` is never taken automatically by either.

**`devp config recommended` is safe for you to run** when the user has asked for the
recommended setup. It is one-shot, prints every change, needs no terminal, and does not
mark the declaration as seen, the walkthrough still opens for them later. It never
overwrites a value the user set: maps and lists gain only what is missing, and a yes-or-no
or number they changed is listed as "Kept yours". `--detected` also leaves off an adapter
whose tool is not on `PATH` and prints the install command as a line of information
(`tools_missing` and `install_hint` in `run --dry-run --json`); do not run it for them. It turns on
`enable_cargo`, `enable_gradle`, `enable_maven`, `enable_swift`, `enable_dart`,
`enable_mix_build`, `enable_vcpkg`, `enable_cmake_build`, `enable_dotnet_build`, `enable_godot`, `enable_unity`, `enable_unreal`, `enable_defold`, `enable_cocos`, `enable_zig`, `enable_stack`, `enable_cabal`, `enable_sbt`, `enable_nx_turbo`, `enable_platformio` and `enable_platformio`, all of which make build
trees deletable, and sets `cache_max_gb` to `default=10`, a reporting ceiling that
still deletes nothing. If the user has already set a ceiling of their own it is left
alone, so running this never throws away a number they picked.

`--with-cautious` additionally sets `allow_manifest_rewrite`, which lets `cargo` and
`go` update `Cargo.lock` and `go.mod` during a restore, files Git tracks. **Do not
pass it unless the user asked for that specifically.** An unexpected working-tree change
is exactly the kind of thing an agent must not cause on somebody’s behalf.

To switch one ecosystem off without touching anything else:

```bash
devp config get disabled_adapters              # (none), or the current list
devp config set disabled_adapters go,composer  # the whole list, not an addition
devp config set disabled_adapters -            # every adapter active again
```

The value is the complete list every time, there is no add or remove verb, so read
the current one before writing a new one or the user loses the rest of their choices.
