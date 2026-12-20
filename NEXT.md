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
