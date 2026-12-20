# hexdbg-ui -- plan

Started 2026-12-20.

## Decisions

| # | Decision | Why |
|---|---|---|
| U1 | **Rust + egui** (eframe, egui_dock, egui_extras, syntect, rfd; egui_kittest for tests) | Same language and release pipeline as hexdbg; immediate mode suits panes redrawn at every stop; dockable windows; virtualized tables for hex/disasm. Not native-looking; source is view-only. |
| U2 | **Separate repo**, not inside hexdbg | hexdbg stays an agent-first engine (its ROADMAP D4); its harness rules do not burden UI work; separate release cadence. |
| U3 | **DAP over a subprocess**, not in-process | Crash isolation from mscordbi; uses the surface hexdbg's difftest already checks. |
| U4 | **`ppdb` is the one crate dependency** | Listing sources and bindable lines before a process exists; DAP has no pre-launch request. |
| U5 | **hexdbg gains capabilities, never UI** | Missing data is built in hexdbg with its tests, then the pin moves; or an issue is left there. |
| U6 | **Toolchain pinned to 1.98.1** (`rust-toolchain.toml`) | egui 0.38 needs >= 1.95; the machine default (1.89) builds hexdbg and is left alone. |

## Spike 1 -- does egui carry a debugger?

DAP client crate; app shell with egui_dock; panes: source (syntect, breakpoint gutter, current
line), call stack, threads, locals, watch, memory/hex, output/console; toolbar (open, launch,
continue, pause, step over/in/out, stop). Done when: launch `corpus/Sample`, a gutter click
binds a breakpoint, the stop shows the line, stack and locals; a value's memory reference
opens in the hex view; all of it in an egui_kittest test and a live test.

**Done 2026-12-20**: both criteria met (egui_kittest over a fake model; live `Session` tests
against hexdbg on `corpus/Sample`). Not yet: the window driven by hand.

## Spike 2

dap-client builders for conditional/hit-count/log breakpoints and `setExceptionBreakpoints`;
variable paging (claimed in `initialize`, not done); an async file dialog. Disassembly pane (hexdbg `disassemble`, instruction stepping, instruction breakpoints);
modules; breakpoints list (conditions, hit counts, logpoints); exception settings; process
picker + attach; `ppdb` pre-launch source browser; saved layout/workspace.

## Needs hexdbg work (tracked there)

- **Registers -- landed in hexdbg 2026-12-20 (`5463217`), launch attribute `showRegisters`; hdbgui's Registers pane uses it (`1edab20`).** Later: editable registers (hexdbg refuses `setVariable` on one today); attach sends it once hdbgui has attach. A `Registers` scope (`presentationHint: "registers"`) on a frame, from
  `ICorDebugRegisterSet`; opt-in by a launch attribute so editors and difftest captures do not
  move by default. Standard DAP, so VS Code would show it too.
- **Found by dap-client (2026-12-20) -- fixed in hexdbg `3d413d4`, except evaluate's memoryReference, which did not reproduce (a local has one; a computed value has none):** a launched debuggee outlives its
  adapter on stdin EOF / SIGTERM / SIGKILL (a crashed UI strands a suspended program); no
  `evaluateName` on variables (Add to Watch, Copy as Expression); no `memoryReference` on an
  `evaluate` result (a watch cannot open memory); one address in two spellings (IP reference
  vs `disassemble`; compare as numbers meanwhile, `requests::parse_address`); `evaluate`'s
  `indexedVariables`/`namedVariables: null`.
- Others as panes find them.

## Not in scope

Dump / post-mortem debugging (a different engine in hexdbg, its Phase 7); source editing;
building projects (hdbgui opens a built program).

## Release

Bundle hexdbg's `tools/package_release.py` archive (hexdbg + dbgshim + notices) beside
`hdbgui`. macOS: `.app`, hardened runtime, notarization. Linux: X11 and Wayland via winit.
Windows: a zip, later an installer.
