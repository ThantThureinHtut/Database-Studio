mod catalog;
mod chrome;
mod connection;
mod demo;
mod dialog;
mod driver_limits;
mod live_catalog;
mod profile;
mod status;
mod storage;
mod theme;
mod toast;
mod tools;
mod updates;
mod workbench;

use gpui_kit::*;

actions!(datastudio, [Quit, ToggleFullScreen]);

fn set_app_menu(cx: &mut App) {
    use gpui_kit::component::input::{
        Copy, Cut, Paste, Redo, Replace, Search, SelectAll, ShowCompletions, Undo,
    };
    use workbench::{
        CloseDataTab, NewConnection, NextWorkspaceTab, PreviousWorkspaceTab, QuickOpen,
        ToggleExplorer,
        query::{
            ExportSqlFile, ImportSqlFile, OpenQueryFile, ReloadQueryFile, RunQuery, SaveQuery,
        },
    };

    let quit = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    let full_screen = if cfg!(target_os = "macos") {
        "ctrl-cmd-f"
    } else {
        "f11"
    };
    cx.bind_keys([
        KeyBinding::new(quit, Quit, None),
        KeyBinding::new(full_screen, ToggleFullScreen, None),
    ]);
    cx.on_action(|_: &ToggleFullScreen, cx| {
        if let Some(active) = cx.active_window() {
            cx.defer(move |cx| {
                let _ = active.update(cx, |_, window, _| window.toggle_fullscreen());
            });
        }
    });
    cx.set_menus([
        Menu::new("DataStudio").items([MenuItem::action("Quit DataStudio", Quit)]),
        Menu::new("File").items([
            MenuItem::action("New Connection", NewConnection),
            MenuItem::action("Quick Open…", QuickOpen),
            MenuItem::action("Open Query File…", OpenQueryFile),
            MenuItem::action("Import SQL File…", ImportSqlFile),
            MenuItem::action("Save Query File", SaveQuery),
            MenuItem::action("Reload from Disk…", ReloadQueryFile),
            MenuItem::action("Export SQL File…", ExportSqlFile),
            MenuItem::separator(),
            MenuItem::action("Close Tab", CloseDataTab),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", Search),
            MenuItem::action("Replace…", Replace),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Explorer", ToggleExplorer),
            MenuItem::action("Toggle Full Screen", ToggleFullScreen),
            MenuItem::separator(),
            MenuItem::action("Next Tab", NextWorkspaceTab),
            MenuItem::action("Previous Tab", PreviousWorkspaceTab),
        ]),
        Menu::new("Query").items([
            MenuItem::action("Run", RunQuery),
            MenuItem::action("Show Completions", ShowCompletions),
        ]),
    ]);
}

fn startup_window_bounds(visible: Option<Bounds<Pixels>>) -> WindowBounds {
    let preferred_size = size(px(1120.), px(720.));
    let bounds = visible.map_or_else(
        || Bounds::new(point(px(0.), px(0.)), preferred_size),
        |visible| {
            let size_with_margin = size(visible.size.width * 0.9, visible.size.height * 0.9);
            Bounds::centered_at(visible.center(), preferred_size.min(&size_with_margin))
        },
    );
    WindowBounds::Windowed(bounds)
}

fn workbench_window_options(cx: &App) -> WindowOptions {
    let visible = cx.primary_display().map(|display| display.visible_bounds());
    WindowOptions {
        window_bounds: Some(startup_window_bounds(visible)),
        ..component::TitleBar::window_options()
    }
}

pub(super) fn initialize_tls_provider() {
    // MongoDB already uses ring. Select it explicitly so Rustls can serve
    // clients even when Tiberius also enables its AWS-LC fallback feature.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn launch() {
    initialize_tls_provider();
    application().with_assets(chrome::DesktopAssets).run(|cx| {
        init(cx);
        toast::init(cx);
        theme::register_fonts(cx);
        connection::init(cx);
        workbench::init(cx);
        workbench::query::init(cx);
        tools::init(cx);
        set_app_menu(cx);
        base::set_reduce_motion_preference(base::ReduceMotionPreference::System, cx);
        theme::Appearance::default().configure_window(cx);

        let restore = cx
            .background_executor()
            .spawn(async { workbench::SessionStartup::load() });
        cx.spawn(async move |cx| {
            let session = restore.await;
            cx.update(|cx| {
                let (window, workbench) =
                    open_window(workbench_window_options(cx), cx, |window, cx| {
                        window.set_window_title("DataStudio");
                        let view = cx.new(|cx| workbench::Workbench::new(window, cx, session));
                        view.update(cx, |view, cx| view.schedule_update_checks(window, cx));
                        let owner = view.downgrade();
                        window.on_window_should_close(cx, move |window, cx| {
                            let owner = owner.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = owner.update(cx, |view, cx| view.request_quit(window, cx));
                            });
                            false
                        });
                        view
                    })
                    .expect("Could not open the DataStudio window");
                let owner = workbench.downgrade();
                cx.on_action(move |_: &Quit, cx| {
                    let owner = owner.clone();
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| {
                            let _ = owner.update(cx, |view, cx| view.request_quit(window, cx));
                        });
                    });
                });
                cx.activate(true);
                let _ = window.update(cx, |_, window, _| window.activate_window());
            });
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::startup_window_bounds;
    use gpui_kit::{Bounds, WindowBounds, point, px, size};

    #[test]
    fn startup_window_centers_at_preferred_size() {
        let visible = Bounds::new(point(px(0.), px(40.)), size(px(1440.), px(820.)));

        assert_eq!(
            startup_window_bounds(Some(visible)),
            WindowBounds::Windowed(Bounds::new(
                point(px(160.), px(90.)),
                size(px(1120.), px(720.)),
            )),
        );
    }

    #[test]
    fn startup_window_leaves_space_on_smaller_displays() {
        let visible = Bounds::new(point(px(0.), px(30.)), size(px(1000.), px(650.)));

        assert_eq!(
            startup_window_bounds(Some(visible)),
            WindowBounds::Windowed(Bounds::new(
                point(px(50.), px(62.5)),
                size(px(900.), px(585.)),
            )),
        );
    }
}
