//! The macOS menu bar. Window behaviour (closing hides the app, the window comes back where
//! it was left) is acorn's: `acorn_app::window`.

use gpui_kit::{
    component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    *,
};

use crate::ui::workspace::{OpenSearch, OpenSettings, QuickSwitch, ShowAbout, ToggleSidebar};

use acorn_app::window::{Hide, HideOthers, Minimize, ShowAll, Zoom};

actions!(puzil_app, [RevealLogs, CheckForUpdates]);

pub fn init(cx: &mut App) {
    acorn_app::window::init(cx);
    cx.on_action(|_: &CheckForUpdates, cx| crate::updates::check_now(cx));
    cx.on_action(|_: &RevealLogs, cx| cx.reveal_path(&crate::accounts::log_dir().join("puzil.log")));
    // ⌘, on macOS, Ctrl+, elsewhere.
    cx.bind_keys([KeyBinding::new(chord!(","), OpenSettings, None)]);
}

/// The menu bar. Installed after the first frame: building it costs ~8 ms of launch, and
/// nobody reaches for a menu in the first frame's time.
pub fn install(cx: &mut App) {
    cx.set_menus([
        Menu::new("Puzil").items([
            MenuItem::action("About Puzil", ShowAbout),
            #[cfg(target_os = "macos")]
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Puzil", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Puzil", crate::Quit),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Actual Size", crate::zoom::ActualSize),
            MenuItem::action("Zoom In", crate::zoom::ZoomIn),
            MenuItem::action("Zoom Out", crate::zoom::ZoomOut),
            MenuItem::separator(),
            MenuItem::action("Show or Hide Sidebar", ToggleSidebar),
        ]),
        Menu::new("Go").items([MenuItem::action("Jump To…", QuickSwitch), MenuItem::action("Search…", OpenSearch)]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom)]),
        Menu::new("Help").items([MenuItem::action(crate::platform::SHOW_LOGS, RevealLogs)]),
    ]);
}
