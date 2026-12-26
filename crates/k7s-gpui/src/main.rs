//! k7s on GPUI. The Kubernetes side is `k7s-core`, the same backend the Tauri
//! app uses; this crate is only the native front end, drawn with the xxplorer
//! Dark design system.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod appearance;
mod assets;
mod backend;
mod dashboard;
mod kinds;
mod model;
mod scale;
#[cfg(feature = "snapshot")]
mod snapshot;
mod theme;
mod ui;
mod update_package;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions, point, prelude::*,
    px, size,
};

actions!(app, [Quit]);

fn main() {
    // A Finder-launched app has no login PATH, which is where kubectl's exec
    // credential plugins live (B74-L). Same fix as the Tauri app.
    #[cfg(unix)]
    {
        let login_path = k7s_core::kube::terminal::login_shell_path();
        if !login_path.is_empty() {
            // SAFETY: single-threaded here; nothing has spawned yet.
            unsafe { std::env::set_var("PATH", login_path) };
        }
    }
    let demo = std::env::var_os("K7S_DEMO").map(|path| match backend::load_events(path.as_ref()) {
        Ok(events) => events,
        Err(e) => {
            eprintln!("k7s: couldn't read the demo events in {}: {e}", path.to_string_lossy());
            std::process::exit(1);
        }
    });

    let (backend, events) = match backend::Backend::start() {
        Ok(started) => started,
        Err(e) => {
            eprintln!("k7s: couldn't start the backend runtime: {e}");
            std::process::exit(1);
        }
    };

    let tinted = if demo.is_some() {
        std::env::var("K7S_TINT").is_ok_and(|value| value == "1")
    } else {
        appearance::load_tint()
    };

    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        theme::load_fonts(cx);
        theme::install(tinted, cx);
        cx.set_global(backend);
        cx.set_app_identity("io.k7s.gpui", "k7s GPUI");

        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.bind_keys(ui::key_bindings());
        cx.bind_keys(mkit::search_field::default_key_bindings());
        cx.bind_keys(mkit::text_field::default_key_bindings());
        cx.bind_keys(mkit::text_area::default_key_bindings());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![Menu {
            name: "k7s".into(),
            items: vec![MenuItem::action("Quit k7s", Quit)],
            disabled: false,
        }]);

        let bounds = Bounds::centered(None, size(px(1320.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(900.), px(520.))),
            titlebar: Some(TitlebarOptions {
                title: Some("k7s".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            ..Default::default()
        };
        let opened =
            cx.open_window(options, |window, cx| cx.new(|cx| ui::Workspace::new(events, demo, tinted, window, cx)));
        match opened {
            Ok(handle) => {
                cx.on_system_notification_response(move |response, cx| {
                    let _ = handle.update(cx, |workspace, window, cx| {
                        workspace.open_notification(&response.tag, window, cx);
                    });
                });
                #[cfg(feature = "snapshot")]
                if !ui::smoke::schedule(handle, cx) {
                    snapshot::schedule(handle, cx);
                }
            }
            Err(e) => {
                eprintln!("k7s: couldn't open the window: {e}");
                cx.quit();
            }
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
