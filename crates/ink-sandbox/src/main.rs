//! Windows live drawing and 240 Hz A/B workbench. Native dependencies are opt-in.
#[cfg(any(test, feature = "gui"))]
mod app;
#[cfg(any(test, feature = "gui"))]
pub mod canvas_widget;
#[cfg(any(test, feature = "gui"))]
pub mod inspector_panel;
#[cfg(any(test, feature = "gui"))]
pub mod mesh_clip;
#[cfg(any(test, feature = "gui"))]
pub mod overlays;
#[cfg(any(test, feature = "gui"))]
pub mod replay;
#[cfg(any(test, feature = "gui"))]
pub mod telemetry_panel;

#[cfg(feature = "gui")]
fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 820.])
            .with_min_inner_size([860., 580.]),
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "InkForge  /  Stroke Lab",
        options,
        Box::new(|cc| Ok(Box::new(app::SandboxApp::new(&cc.egui_ctx)))),
    )
}

#[cfg(not(feature = "gui"))]
fn main() {
    println!(
        "Start InkForge Stroke Lab with cargo run --locked --release -p ink-sandbox --features gui"
    );
}
