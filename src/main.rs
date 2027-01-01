rust_i18n::i18n!("locales", fallback = "en");

/// Translate by key, returns `String` (`rust_i18n::t!` returns `Cow`).
macro_rules! tr {
    ($($t:tt)*) => { rust_i18n::t!($($t)*).into_owned() };
}

mod app;
mod daemon;
mod desktop;
mod feed;
mod menu;
mod net;
mod settings;
mod store;
mod tile;
mod tray;

/// Name of the runtime folder, config folder, cache folder, app id and window class.
pub const APP_ID: &str = "wslides";

fn usage() {
    println!(
        "Usage: wslides [--daemon | --next | --reload | --quit | --print-url | --tile]\n\n\
         (none)       open the window (starts the background service with its tray icon)\n\
         --daemon     run the background service: timer, downloads, tray icon\n\
         --next       show the next wallpaper now\n\
         --reload     make the service read the settings again\n\
         --quit       stop the service\n\
         --print-url  print the feed address of the current settings\n\
         --tile       write the live tile of the wdock Start screen"
    );
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let code = match arg.as_str() {
        "" | "--ui" => {
            if w11ui::instance::forward(APP_ID, &[]) {
                return;
            }
            let s = settings::Settings::load();
            settings::init_language(&s);
            let opts = w11ui::chrome::native_options(&tr!("app.name"), APP_ID, [940.0, 600.0]);
            match eframe::run_native(
                APP_ID,
                opts,
                Box::new(move |cc| Ok(Box::new(app::App::new(cc, s)))),
            ) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("wslides: {e}");
                    1
                }
            }
        }
        // the live tile of the wdock Start screen (X-W11-Tile): write it, exit
        "--tile" => tile::run(),
        "--daemon" => {
            net::install_tls();
            daemon::run()
        }
        "--next" => {
            if daemon::ensure() && daemon::send(daemon::Cmd::Next) {
                0
            } else {
                1
            }
        }
        "--reload" | "--quit" => {
            let c = if arg == "--reload" {
                daemon::Cmd::Reload
            } else {
                daemon::Cmd::Quit
            };
            if daemon::send(c) {
                0
            } else {
                eprintln!("{}", tr!("cli.not_running"));
                1
            }
        }
        "--print-url" => {
            let s = settings::Settings::load();
            match feed::feed_url(&s.source(), &s.resolution(), 1) {
                Ok(u) => {
                    println!("{u}");
                    if let Some(p) = feed::public_feed_url(&s.source()) {
                        println!("{p}");
                    }
                    0
                }
                Err(e) => {
                    eprintln!("wslides: {e:?}");
                    1
                }
            }
        }
        "-h" | "--help" => {
            usage();
            0
        }
        "-V" | "--version" => {
            println!("wslides {}", env!("CARGO_PKG_VERSION"));
            0
        }
        other => {
            eprintln!("wslides: unknown option {other}");
            usage();
            2
        }
    };
    std::process::exit(code);
}
