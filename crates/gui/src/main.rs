mod app;
mod cover_cache;
mod detail_view;
mod guides;
mod i18n;
mod state;
mod theme;
mod worker;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Save Manager")
            .with_app_id("save-manager")
            .with_inner_size([1160.0, 740.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Save Manager",
        options,
        Box::new(|cc| Ok(Box::new(app::SaveManagerApp::new(cc)))),
    )
}
