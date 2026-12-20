# hexdbg-ui

A standalone, cross-platform debugger GUI for .NET (Windows, Linux, macOS), built on the
[hexdbg](https://github.com/hexbinoct/hexdbg) engine. For people who debug outside an IDE, or
on a machine where the project was not built: open a program, launch or attach, set
breakpoints, and work in source, call stack, locals/watch, memory (hex), disassembly,
modules and registers windows.

The release binary is `hdbgui` (`hdbgui.exe` on Windows).

## How it relates to hexdbg

- **hexdbg-ui never links the engine.** It runs the `hexdbg` binary as a subprocess and
  speaks DAP to it over stdio, exactly as VS Code and Zed do. A crash in the debugger's native
  layer ends a session, not the UI.
- **One crate dependency:** hexdbg's `ppdb` (pure Rust portable-PDB reader), to browse a
  program's sources and breakpoint lines before launching it.
- **The binary is pinned** (`hexdbg.pin`, a hexdbg commit), like hexdbg pins its oracles.
- **hexdbg gains capabilities, never UI.** When the GUI needs something DAP or the engine does
  not carry (registers, for one), it is built in hexdbg with hexdbg's tests, and this repo
  moves its pin.

## Build

```
cargo build --release      # toolchain pinned in rust-toolchain.toml
```

Development finds the adapter at `$HEXDBG_PATH`, else beside the `hdbgui` binary, else the
sibling checkout `../hexdbg/hexdbg/target/release/hexdbg`.

Licensed MIT OR Apache-2.0, as hexdbg is.
