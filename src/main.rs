#![windows_subsystem = "windows"]

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

mod app;
mod app_dirs;
mod child_process;
mod diagnostics;
mod gpu;
mod hardware;
mod i18n;
mod import;
mod mirror;
mod model;
mod ocr;
mod parakeet;
mod sync_file;
mod update;

fn main() {
    if let Some(exit_code) = update::maybe_run_updater_mode() {
        std::process::exit(exit_code);
    }
    diagnostics::init();
    Application::new().run(|cx: &mut App| {
        app::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1140.), px(780.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(740.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(app_dirs::NAME.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| app::Workspace::new(window, cx)),
        )
        .expect("Failed to open ListenFolio window");
        cx.activate(true);
    });
}
