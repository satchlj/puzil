//! Puzil's own settings: app-wide defaults, which each server can override. Settings that
//! Zulip owns (notifications, privacy, profile) live on the server and are edited through
//! its API instead (see `ui::settings_view`).
//!
//! Stored in `<data dir>/settings.json`: `{ "app": {...}, "servers": { "<realm>": {...} } }`.
//! Every field is optional; the effective value is the server's, else the app's, else the
//! built-in default.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::theme::Palette;

pub use acorn_theme::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    System,
    Reduced,
    Full,
}

/// Maximum number of emojis kept in the hover reaction bar.
pub const MAX_QUICK_REACTIONS: usize = 12;

/// One emoji shown in a message's hover reaction toolbar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickReaction {
    pub name: String,
    pub code: String,
    /// `"unicode_emoji"` or `"realm_emoji"`.
    #[serde(default = "default_reaction_kind")]
    pub kind: String,
}

fn default_reaction_kind() -> String {
    "unicode_emoji".into()
}

impl QuickReaction {
    pub fn defaults() -> Vec<Self> {
        puzil_overlay::QUICK
            .iter()
            .map(|(name, code, _)| Self {
                name: (*name).to_string(),
                code: (*code).to_string(),
                kind: "unicode_emoji".into(),
            })
            .collect()
    }

    pub fn glyph(&self) -> Option<String> {
        (self.kind == "unicode_emoji")
            .then(|| puzil_render::ast::emoji_glyph(&self.code))
            .flatten()
    }

    pub fn same(&self, kind: &str, code: &str) -> bool {
        self.kind == kind && self.code == code
    }
}

/// One layer of settings. `None` means "not set here".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub palette: Option<String>,
    pub mode: Option<Mode>,
    pub clock_24h: Option<bool>,
    pub motion: Option<Motion>,
    pub dms_shown: Option<usize>,
    pub active_days: Option<u32>,
    pub show_muted_channels: Option<bool>,
    pub auto_read: Option<bool>,
    pub group_minutes: Option<u32>,
    /// Dragging a topic onto a channel in the sidebar opens Move topic.
    pub drag_topics: Option<bool>,
    /// Autocorrect where Puzil decides (macOS has a system setting, which Puzil follows).
    pub autocorrect: Option<bool>,
    /// Emojis shown in a message's hover toolbar (in order).
    pub quick_reactions: Option<Vec<QuickReaction>>,
    /// The welcome (theme choice) has been shown. App layer only.
    pub onboarded: Option<bool>,
    /// The server that was showing last (its realm URL). App layer only.
    pub last_server: Option<String>,
    /// The sidebar is hidden (⌘\\). App layer only.
    pub sidebar_hidden: Option<bool>,
    /// The window's zoom (⌘+ / ⌘−), 1 for actual size. App layer only.
    pub zoom: Option<f32>,
}

/// Every setting resolved for one server.
#[derive(Debug, Clone, PartialEq)]
pub struct Effective {
    pub palette: Palette,
    pub mode: Mode,
    pub clock_24h: bool,
    pub motion: Motion,
    pub dms_shown: usize,
    pub active_days: u32,
    pub show_muted_channels: bool,
    pub auto_read: bool,
    pub group_minutes: u32,
    pub drag_topics: bool,
    pub autocorrect: bool,
    pub quick_reactions: Vec<QuickReaction>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    app: Prefs,
    servers: BTreeMap<String, Prefs>,
}

pub struct Settings {
    path: PathBuf,
    file: File,
}

/// The app's one `Settings`, reachable from anywhere.
pub struct SettingsHandle(pub Entity<Settings>);
impl Global for SettingsHandle {}

/// Which layer a change goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    App,
    Server(String),
}

static CLOCK_24H: AtomicBool = AtomicBool::new(false);

/// Whether times show as 24-hour (read by `ui::fmt`).
pub fn clock_24h() -> bool {
    CLOCK_24H.load(Ordering::Relaxed)
}

pub fn init(cx: &mut App) {
    let path = crate::accounts::data_dir().join("settings.json");
    let file: File = std::fs::read_to_string(&path).ok().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    // Environment overrides from before Settings existed still win, for testing.
    let entity = cx.new(|_| Settings { path, file });
    cx.set_global(SettingsHandle(entity));
}

pub fn handle(cx: &App) -> Entity<Settings> {
    cx.global::<SettingsHandle>().0.clone()
}

/// The effective settings for `realm` (or the app defaults with `None`).
pub fn effective(cx: &App, realm: Option<&str>) -> Effective {
    handle(cx).read(cx).resolve(realm)
}

impl Settings {
    pub fn layer(&self, scope: &Scope) -> Prefs {
        match scope {
            Scope::App => self.file.app.clone(),
            Scope::Server(r) => self.file.servers.get(r).cloned().unwrap_or_default(),
        }
    }

    pub fn resolve(&self, realm: Option<&str>) -> Effective {
        let s = realm.and_then(|r| self.file.servers.get(r)).cloned().unwrap_or_default();
        let a = &self.file.app;
        macro_rules! pick {
            ($f:ident, $d:expr) => {
                s.$f.clone().or_else(|| a.$f.clone()).unwrap_or($d)
            };
        }
        let env_palette = std::env::var("PUZIL_PALETTE").ok();
        let palette = s
            .palette
            .clone()
            .or_else(|| a.palette.clone())
            .or(env_palette)
            .and_then(|p| Palette::from_name(&p))
            // A saved Omarchy choice counts only while Omarchy's theme is there.
            .filter(|p| *p != Palette::Omarchy || p.sets_mode())
            .unwrap_or_else(Palette::default_for_desktop);
        let env_mode = match std::env::var("PUZIL_THEME").as_deref() {
            Ok("dark") => Some(Mode::Dark),
            Ok("light") => Some(Mode::Light),
            _ => None,
        };
        Effective {
            palette,
            mode: s.mode.or(a.mode).or(env_mode).unwrap_or(Mode::System),
            clock_24h: pick!(clock_24h, false),
            motion: pick!(motion, Motion::System),
            dms_shown: pick!(dms_shown, 3),
            active_days: pick!(active_days, 7),
            show_muted_channels: pick!(show_muted_channels, true),
            auto_read: pick!(auto_read, std::env::var_os("PUZIL_NO_AUTO_READ").is_none()),
            group_minutes: pick!(group_minutes, 7),
            drag_topics: pick!(drag_topics, false),
            autocorrect: pick!(autocorrect, true),
            quick_reactions: pick!(quick_reactions, QuickReaction::defaults()),
        }
    }

    /// Changes one layer and saves.
    pub fn update(&mut self, scope: &Scope, f: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let layer = match scope {
            Scope::App => &mut self.file.app,
            Scope::Server(r) => self.file.servers.entry(r.clone()).or_default(),
        };
        f(layer);
        if let Scope::Server(r) = scope
            && self.file.servers.get(r).is_some_and(|p| *p == Prefs::default())
        {
            self.file.servers.remove(r);
        }
        match serde_json::to_string_pretty(&self.file) {
            Ok(j) => {
                if let Err(e) = std::fs::write(&self.path, j) {
                    tracing::warn!("saving settings: {e}");
                }
            }
            Err(e) => tracing::warn!("saving settings: {e}"),
        }
        cx.notify();
    }
}

/// Whether the sidebar is hidden.
pub fn sidebar_hidden(cx: &App) -> bool {
    handle(cx).read(cx).file.app.sidebar_hidden.unwrap_or(false)
}

/// Hides or shows the sidebar, and remembers it.
pub fn set_sidebar_hidden(hidden: bool, cx: &mut App) {
    handle(cx).update(cx, |s, cx| s.update(&Scope::App, |p| p.sidebar_hidden = hidden.then_some(true), cx));
}

/// Adds or removes `emoji` from the hover reaction bar for `realm`. Writes to the server's
/// layer when it already overrides quick reactions or when `emoji` is a custom realm emoji,
/// otherwise updates the app-wide default.
pub fn toggle_quick_reaction(realm: &str, emoji: QuickReaction, cx: &mut App) {
    handle(cx).update(cx, |s, cx| {
        let server_scope = Scope::Server(realm.to_string());
        let use_server = s.layer(&server_scope).quick_reactions.is_some() || emoji.kind != "unicode_emoji";
        let scope = if use_server { server_scope } else { Scope::App };
        let mut list = s.resolve(Some(realm)).quick_reactions;
        if let Some(i) = list.iter().position(|q| q.same(&emoji.kind, &emoji.code)) {
            list.remove(i);
        } else if list.len() < MAX_QUICK_REACTIONS {
            list.push(emoji);
        }
        s.update(&scope, |p| p.quick_reactions = Some(list), cx);
    });
}

/// Resets the hover reaction bar to the built-in defaults (dropping a server override if one
/// exists, or clearing the app-wide override).
pub fn reset_quick_reactions(realm: &str, cx: &mut App) {
    handle(cx).update(cx, |s, cx| {
        let server_scope = Scope::Server(realm.to_string());
        if s.layer(&server_scope).quick_reactions.is_some() {
            s.update(&server_scope, |p| p.quick_reactions = None, cx);
        } else {
            s.update(&Scope::App, |p| p.quick_reactions = None, cx);
        }
    });
}

/// Applies what isn't read on demand: the clock and the motion preference.
pub fn apply_globals(e: &Effective, cx: &mut App) {
    CLOCK_24H.store(e.clock_24h, Ordering::Relaxed);
    acorn_spell::set_autocorrect(e.autocorrect);
    match e.motion {
        Motion::Reduced => cx.set_reduce_motion(true),
        Motion::Full => cx.set_reduce_motion(false),
        Motion::System => {}
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{File, Prefs, QuickReaction, Settings};

    #[test]
    fn quick_reactions_default_and_override() {
        let mut file = File::default();
        let s = Settings { path: PathBuf::new(), file: file.clone() };
        let eff = s.resolve(Some("https://a.example"));
        assert_eq!(eff.quick_reactions, QuickReaction::defaults());
        assert_eq!(eff.quick_reactions[0].glyph().as_deref(), Some("👍"));

        let custom = vec![QuickReaction { name: "fire".into(), code: "1f525".into(), kind: "unicode_emoji".into() }];
        file.app.quick_reactions = Some(custom.clone());
        let s = Settings { path: PathBuf::new(), file: file.clone() };
        assert_eq!(s.resolve(Some("https://a.example")).quick_reactions, custom);

        let srv = vec![QuickReaction { name: "rocket".into(), code: "1f680".into(), kind: "unicode_emoji".into() }];
        file.servers.insert("https://a.example".into(), Prefs { quick_reactions: Some(srv.clone()), ..Default::default() });
        let s = Settings { path: PathBuf::new(), file };
        assert_eq!(s.resolve(Some("https://a.example")).quick_reactions, srv);
        assert_eq!(s.resolve(Some("https://b.example")).quick_reactions, custom);
    }
}
