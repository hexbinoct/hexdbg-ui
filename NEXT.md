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
