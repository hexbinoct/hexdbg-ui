# Resume here

## 2026-12-20 -- repo created (Mac)

Scaffold only: Cargo workspace, `dap-client` with its public API as the contract (bodies
`todo!()`), `hdbgui` binary stub, deps (egui 0.38.1, egui_dock 0.23, egui_extras, syntect,
rfd, egui_kittest), toolchain 1.98.1, `hexdbg.pin`. Not on GitHub yet: creating the repo and
pushing are the user's call.

Next: Spike 1 (`ROADMAP.md`).

## 2026-12-20 -- dap-client done

`17eb59d`, `5f0bd45`, `ae77acb`. 21 unit + 5 spawn tests; live 2 of 2 against hexdbg
`2bb1739` (`cargo test -p dap-client -- --ignored --skip known_gap`, `DOTNET_ROOT=~/.dotnet`).
`corpus/Sample` (lines marked `// bp:...`). The observed DAP shapes are in the dap-client tests;
the five hexdbg gaps are in ROADMAP "Needs hexdbg work" and are being fixed on a hexdbg branch.
`known_gap_kill_takes_the_debuggee_with_it` fails on purpose until hexdbg ends a launched
program when its client goes away. dap-client notes: a protocol error surfaces on the event
channel only as `Closed` (no `Incoming` variant for it); a set-but-missing `$HEXDBG_PATH` falls
through silently -- hdbgui should warn.

## 2026-12-20 -- hdbgui Spike 1 done

`925a30a`..`060a038`. `model` / `command` / `session` (`Core`: the DAP state machine, no I/O;
`Session`: Pendings polled each frame) / `panes` / `app` (egui_dock, toolbar, F5/F10/F11...,
layout and recent programs persisted). Tests: 24 unit (7 replay a recorded hexdbg transcript,
`tests/fixtures/shapes-transcript.json`), 25 egui_kittest, 2 live (`-- --ignored`). Screenshot
render: `HDBGUI_SCREENSHOT=...`. Known limits: synchronous rfd dialog; args split on whitespace;
tabs cannot close (no View menu); 512-byte memory pages. egui 0.38 API notes are in the agent's
commit messages: `App::ui` replaces `update`, `Panel::top(..)`, `Id::new` deprecated.

hexdbg's `showRegisters` landed on hexdbg main (`5463217`); its gates are running. **Next:** the
Registers pane (set `showRegisters`, show `Registers (partial)` as such), move `hexdbg.pin`, then
Spike 2. Drive the real window by hand once.

## 2026-12-20 -- Registers pane done; pin on hexdbg `5463217`

`fd90856`, `1540891`, `c25f466`, `1edab20`. hdbgui launches with `showRegisters`
(`requests::show_registers`); scopes are handled by kind (`presentationHint`, then name), never
"the first scope". Registers are fetched at **every stop** (one cheap request), because marking
what changed needs each stop's values; change marks are per thread, against that thread's
previous stop, leaf set only -- a caller's partial set is shown labelled and never compared.
`app::restore_layout` adds a tab a saved layout lacks instead of discarding the layout.
Tests: hdbgui unit 29, kittest 33, live 3 (x4 in a row); dap-client unit 22, spawn 5, live 2.
hexdbg's registers behaved as documented; nothing to report there.

**Next:** Spike 2 (`ROADMAP.md`); drive the real window by hand once; the hexdbg gaps branch
(debuggee outliving its adapter, `evaluateName`) lands, then the pin moves and `known_gap_*` goes.

## 2026-12-20 -- pin on hexdbg `3d413d4`; the hexdbg gaps are fixed there

hexdbg merged the five gaps (its NEXT.md): a launched program now ends when its adapter does
(EOF/signals as a disconnect; a watchdog for SIGKILL); `evaluateName` on rows; one address
spelling (`0x`, lowercase, unpadded); `evaluate`'s null counts absent; the `process` event
(`systemProcessId`). `known_gap_kill...` renamed `kill_takes_the_debuggee_with_it` and passes;
the live command is plain `cargo test -- --ignored` again (3 + 5 + 3 green on hexdbg `3d413d4`).

**Next in hdbgui:** use `evaluateName` (Add to Watch from Locals, Copy as Expression); show the
`process` event's pid in the status bar; Spike 2.
