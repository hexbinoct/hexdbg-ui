//! hdbgui: a standalone debugger window for .NET, driving the `hexdbg` adapter over DAP.
//!
//! - [`model`]: plain data for everything the panes show.
//! - [`command`]: what the user asked for.
//! - [`panes`]: one function per window, `fn ui(ui, &Model, &mut Vec<Command>)`.
//! - [`session`]: the only module that touches `dap-client`.
//! - [`app`]: the eframe app, the toolbar, the dock layout.

pub mod app;
pub mod command;
pub mod model;
pub mod panes;
pub mod session;

pub use app::HdbgApp;
