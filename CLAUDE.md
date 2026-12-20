# Working in this repo

**Read `NEXT.md` first** (resume point), then `ROADMAP.md`. `docs/architecture.html` is the
picture of how this repo, hexdbg and the editors fit together.

## The boundary with hexdbg is the point

- The GUI talks to hexdbg **only over DAP**, to a subprocess. Do not add the `engine`,
  `icordebug` or `hexdbg` crates as dependencies. `ppdb` is the single exception (pre-launch
  PDB browsing).
- **Do not work around hexdbg here.** If a window needs data DAP or the engine does not give,
  the change is made in the hexdbg repo (engine capability + DAP surface + hexdbg's own tests,
  then its difftest and vscode-smoke rules), and `hexdbg.pin` moves. Or an issue is left in
  hexdbg and the window says what it lacks. Never parse hexdbg's stderr, never guess.
- hexdbg-ui adds nothing UI-shaped to hexdbg. "hexdbg gains capabilities, never UI."

## Build and test

```
cargo build --release
cargo test                  # unit + egui_kittest UI tests (headless)
cargo test -- --ignored --skip known_gap   # live: the real hexdbg against corpus/ (needs it built)
HDBGUI_SCREENSHOT=/path/out.png cargo test -p hdbgui --test ui render_the_layout   # wgpu render
```

`known_gap_*` tests fail on purpose until hexdbg fixes what they name (NEXT.md); drop the
`--skip` once the pin moves past the fix. Live tests need the hexdbg release binary (`cd ../hexdbg/hexdbg && cargo build --release`)
and the corpus built (`dotnet build corpus/Sample`). On the Mac, use `~/.dotnet`
(`export DOTNET_ROOT=$HOME/.dotnet PATH=$HOME/.dotnet:$PATH`): the PATH dotnet is 8.0-only.
**Export `DOTNET_ROOT` too**: hexdbg finds the runtime through it. `global.json` keeps the corpus on a .NET 10 SDK; do not delete it.

egui_kittest's built-in accessibility check is off: egui_dock 0.23's splitters have no name.
`tests/common::check_names` runs the same check and skips them. Name every input widget
(`accessible_name`); a `hint_text` is not a label.

kittest only builds rows that are on screen: a test over a long grid needs a tall harness
(`common::harness_sized`); a double-click test needs `with_step_dt(1/60)` (`common::harness_built`),
kittest's default 0.25 s frame being slower than egui's 0.3 s double-click.

Before a live run, check hexdbg's suite is not running with `pgrep -f 'Python.*-m [d]ifftest\.run'`
(a bare `difftest.run` pattern matches the shell doing the check).

## UI rules

- **The frame never blocks.** Every DAP request is sent with `Client::request` and polled with
  `Pending::try_take`; the reader thread's waker calls `request_repaint`.
- **Panes read the model and emit commands.** Panes do not hold a `Client`. `session.rs` turns
  commands into requests and responses/events into the model. This is what makes panes
  testable with `egui_kittest` and a fake model.
- **Show what the adapter said.** A refused evaluation, an unreadable memory row (`??`), an
  instruction the adapter could not decode, is shown as such, never filled in.
