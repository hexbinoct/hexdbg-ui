//! `hdbgui [PROGRAM.dll [ARGS...]]`: open the window, with a program preloaded if given.

fn main() -> eframe::Result {
    let mut argv = std::env::args().skip(1);
    let preload = argv.next().map(|program| (program, argv.collect::<Vec<_>>()));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("hexdbg-ui").with_inner_size([1400.0, 900.0]),
        ..Default::default()
    };
    eframe::run_native("hexdbg-ui", options, Box::new(move |cc| Ok(Box::new(hdbgui::HdbgApp::new(cc, preload)))))
}
