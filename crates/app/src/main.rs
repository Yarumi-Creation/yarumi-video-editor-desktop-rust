//! Yarumi desktop application entry point.

mod app;
mod autosave;
mod manim;
mod plugins;
mod preview;
mod proxy;
mod scopes;
mod theme;
mod transport;
mod view;
mod web;

use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    // Used by scripts/package-windows.ps1 to check that the bundled libraries load.
    if std::env::args().any(|a| a == "--version") {
        println!("Yarumi {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    tracing::info!("Yarumi {} starting", env!("CARGO_PKG_VERSION"));

    let ui = yarumi_ui::MainWindow::new()?;
    let app = Rc::new(RefCell::new(app::App::new(&ui)));
    app::install(&app);
    app::wire(&ui, &app);
    app::offer_recovery(&app);
    // "Open with Yarumi" passes files as arguments.
    let files = std::env::args_os().skip(1).map(std::path::PathBuf::from).collect();
    app::open_files(&app, files);

    // Playback sampling timer. It only reads the Instant-based clock; it is not the clock.
    let timer = slint::Timer::default();
    {
        let app = app.clone();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(4),
            move || {
                if let Ok(mut a) = app.try_borrow_mut() {
                    a.tick();
                }
            },
        );
    }

    let ran = ui.run();
    app.borrow_mut().web_quit();
    ran?;
    Ok(())
}
