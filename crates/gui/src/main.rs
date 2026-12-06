mod app;
mod cover_cache;
mod detail_view;
mod guides;
mod i18n;
mod state;
mod theme;
mod views;
mod worker;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("meosave-manager")
            .with_app_id("meosave-manager")
            .with_inner_size([1160.0, 740.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "meosave-manager",
        options,
        Box::new(|cc| Ok(Box::new(app::SaveManagerApp::new(cc)))),
    )
}
