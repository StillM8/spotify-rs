mod app;
mod backend;
mod config;
mod model;
mod spotify_link;
mod theme;

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([880.0, 560.0])
            .with_title("Spotify-rs"),
        ..Default::default()
    };
    eframe::run_native(
        "Spotify-rs",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
