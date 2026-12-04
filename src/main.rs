#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod compression;
mod excel;
mod files;
mod ui;

fn main() -> iced::Result {
    let icon = iced::window::icon::from_rgba(
        include_bytes!("../assets/pdf-compressor.rgba").to_vec(),
        256,
        256,
    )
    .expect("embedded app icon should be valid");

    iced::application(app::App::default, app::update, ui::view)
        .title("PDF Compressor")
        .theme(app::theme)
        .subscription(app::subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(800.0, 900.0),
            icon: Some(icon),
            ..iced::window::Settings::default()
        })
        .run()
}
