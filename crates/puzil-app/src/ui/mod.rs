pub mod account_panel;
pub mod avatar;
pub mod blocks;
pub mod browser;
pub mod channel_settings;
pub mod composer;
pub mod conversation;
pub mod emoji_picker;
pub mod fmt;
pub mod kit;
pub mod login;
pub mod motion;
pub mod people_picker;
pub mod move_dialog;
pub mod rich;
pub mod search;
pub mod sidebar;
pub mod settings_view;
pub mod sidebar_menu;
pub mod switcher;
pub mod welcome;
pub mod workspace;

/// The left padding of a main view's 48px header: wider while the sidebar is hidden, to
/// clear the window's traffic lights and the button that shows the sidebar again.
pub fn header_left(cx: &gpui_kit::App) -> f32 {
    if crate::settings::sidebar_hidden(cx) { crate::zoom::lights_inset() + 36. } else { 16. }
}
