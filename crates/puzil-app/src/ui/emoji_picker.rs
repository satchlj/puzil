//! Reaction emoji picker: searches all Zulip Unicode and custom realm emojis, browses by
//! category in a virtualized grid, and lets the user customize the hover reaction bar right
//! from the picker (or jump to Settings → Messages).

use std::{collections::HashSet, rc::Rc};

use acorn_kit::keys::FieldEscape;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    icons,
    media::ImgState,
    session::{EmojiEntry, Session},
    settings::{self, MAX_QUICK_REACTIONS, QuickReaction},
    theme::Theme,
};

const COLS: usize = 8;
const CELL: f32 = 34.;
const ROW_H: f32 = 36.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedEmoji {
    pub name: String,
    pub code: String,
    pub kind: String,
}

impl From<PickedEmoji> for QuickReaction {
    fn from(e: PickedEmoji) -> Self {
        Self { name: e.name, code: e.code, kind: e.kind }
    }
}

pub enum EmojiPickerEvent {
    Picked(PickedEmoji),
    OpenSettings,
    Dismiss,
}

#[derive(Clone)]
pub enum PickerMode {
    /// Reacting to a message: highlights reactions we already put on it, and offers inline
    /// customization of the hover bar (plus a link to Settings → Messages).
    React { my_reactions: HashSet<(String, String)> },
    /// Picking emojis for the hover bar in Settings: highlights emojis already in the list.
    Settings { allow_custom: bool, selected: Vec<QuickReaction> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cell {
    name: String,
    code: String,
    kind: String,
    glyph: Option<String>,
    img_url: Option<String>,
}

enum Row {
    Header(&'static str),
    Cells(Vec<Cell>),
}

#[derive(Clone, Copy)]
struct CategoryTab {
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    row: usize,
}

pub struct EmojiPicker {
    session: Entity<Session>,
    theme: Rc<Theme>,
    mode: PickerMode,
    input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    hovered: Option<Cell>,
    /// True while editing the hover reaction bar inline inside the reaction picker.
    editing_hover: bool,
    rows: Rc<Vec<Row>>,
    tabs: Vec<CategoryTab>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EmojiPickerEvent> for EmojiPicker {}

impl EmojiPicker {
    pub fn new(session: Entity<Session>, theme: Rc<Theme>, mode: PickerMode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji…"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let images = session.read(cx).images.clone();
        let subs = vec![
            cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| match e {
                InputEvent::Change => {
                    this.rebuild_rows(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(cell) = this.first_cell() {
                        this.pick_cell(cell, cx);
                    }
                }
                _ => {}
            }),
            cx.observe(&session, |this, _, cx| {
                this.rebuild_rows(cx);
                cx.notify();
            }),
            cx.observe(&images, |_, _, cx| cx.notify()),
            cx.observe(&settings::handle(cx), |this, _, cx| {
                this.rebuild_rows(cx);
                cx.notify();
            }),
        ];
        let mut picker = Self {
            session,
            theme,
            mode,
            input,
            scroll: UniformListScrollHandle::new(),
            hovered: None,
            editing_hover: false,
            rows: Rc::new(Vec::new()),
            tabs: Vec::new(),
            _subs: subs,
        };
        picker.rebuild_rows(cx);
        picker
    }

    pub fn set_theme(&mut self, theme: Rc<Theme>, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn set_selected(&mut self, selected: Vec<QuickReaction>, cx: &mut Context<Self>) {
        if let PickerMode::Settings { selected: cur, .. } = &mut self.mode {
            *cur = selected;
            cx.notify();
        }
    }

    fn first_cell(&self) -> Option<Cell> {
        self.rows.iter().find_map(|r| match r {
            Row::Cells(v) => v.first().cloned(),
            Row::Header(_) => None,
        })
    }

    fn pick_cell(&mut self, cell: Cell, cx: &mut Context<Self>) {
        if self.editing_hover {
            let realm = self.session.read(cx).account.realm.clone();
            settings::toggle_quick_reaction(
                &realm,
                QuickReaction { name: cell.name, code: cell.code, kind: cell.kind },
                cx,
            );
            return;
        }
        cx.emit(EmojiPickerEvent::Picked(PickedEmoji { name: cell.name, code: cell.code, kind: cell.kind }));
    }

    fn allow_custom(&self) -> bool {
        match &self.mode {
            PickerMode::React { .. } => true,
            PickerMode::Settings { allow_custom, .. } => *allow_custom,
        }
    }

    fn rebuild_rows(&mut self, cx: &App) {
        let query = self.input.read(cx).value().trim().to_string();
        let s = self.session.read(cx);
        let realm = s.account.realm.clone();
        let allow_custom = self.allow_custom();

        let mut custom: Vec<Cell> = if allow_custom {
            let mut v: Vec<Cell> = s
                .state
                .realm_emoji
                .values()
                .filter(|e| !e.deactivated)
                .map(|e| Cell {
                    name: e.name.clone(),
                    code: e.id.clone(),
                    kind: "realm_emoji".into(),
                    glyph: None,
                    img_url: Some(e.source_url.clone()),
                })
                .collect();
            v.sort_by(|a, b| a.name.cmp(&b.name));
            v
        } else {
            Vec::new()
        };

        let fallback;
        let catalog: &[EmojiEntry] = if s.emoji_catalog.is_empty() {
            fallback = fallback_catalog();
            &fallback
        } else {
            &s.emoji_catalog
        };

        let mut rows = Vec::new();
        let mut tabs = Vec::new();

        if !query.is_empty() {
            let q = query.to_lowercase();
            let q_norm = q.replace([' ', '-'], "_");
            let q_glyph = strip_vs(&query);

            let mut scored_custom: Vec<(u8, usize, Cell)> = custom
                .drain(..)
                .filter_map(|c| {
                    let n = c.name.to_lowercase();
                    let tier = if n == q_norm {
                        0
                    } else if n.starts_with(&q_norm) {
                        1
                    } else if n.contains(&q_norm) {
                        2
                    } else {
                        return None;
                    };
                    Some((tier, n.len(), c))
                })
                .collect();
            scored_custom.sort_by(|a, b| (a.0, a.1, &a.2.name).cmp(&(b.0, b.1, &b.2.name)));

            let mut scored_uni: Vec<(u8, usize, &EmojiEntry)> = catalog
                .iter()
                .filter_map(|e| {
                    let tier = match_tier(e, &q_norm, &q_glyph)?;
                    Some((tier, e.name.len(), e))
                })
                .collect();
            scored_uni.sort_by(|a, b| (a.0, a.1, &a.2.name).cmp(&(b.0, b.1, &b.2.name)));

            let mut matches: Vec<Cell> = scored_custom.into_iter().map(|(_, _, c)| c).collect();
            matches.extend(scored_uni.into_iter().map(|(_, _, e)| Cell {
                name: e.name.clone(),
                code: e.code.clone(),
                kind: "unicode_emoji".into(),
                glyph: Some(e.glyph.clone()),
                img_url: None,
            }));
            push_grid(&mut rows, matches);
        } else {
            // Quick reactions at the top when reacting to a message.
            if matches!(self.mode, PickerMode::React { .. }) {
                let quick = settings::effective(cx, Some(&realm)).quick_reactions;
                let quick_cells: Vec<Cell> = quick
                    .into_iter()
                    .filter_map(|q| {
                        if q.kind == "unicode_emoji" {
                            let glyph = q.glyph()?;
                            Some(Cell { name: q.name, code: q.code, kind: q.kind, glyph: Some(glyph), img_url: None })
                        } else {
                            let re = s.state.realm_emoji.get(&q.code).filter(|e| !e.deactivated)?;
                            Some(Cell {
                                name: re.name.clone(),
                                code: re.id.clone(),
                                kind: q.kind,
                                glyph: None,
                                img_url: Some(re.source_url.clone()),
                            })
                        }
                    })
                    .collect();
                if !quick_cells.is_empty() {
                    tabs.push(CategoryTab { id: "tab-quick", glyph: "⭐", label: "Quick reactions", row: rows.len() });
                    rows.push(Row::Header("Quick reactions"));
                    push_grid(&mut rows, quick_cells);
                }
            }

            if !custom.is_empty() {
                tabs.push(CategoryTab { id: "tab-custom", glyph: "✨", label: "Custom", row: rows.len() });
                rows.push(Row::Header("Custom"));
                push_grid(&mut rows, custom);
            }

            let mut buckets: [Vec<Cell>; 7] = Default::default();
            for e in catalog {
                let cat = categorize(&e.code);
                buckets[cat].push(Cell {
                    name: e.name.clone(),
                    code: e.code.clone(),
                    kind: "unicode_emoji".into(),
                    glyph: Some(e.glyph.clone()),
                    img_url: None,
                });
            }
            const CATS: [(&str, &str, &str); 7] = [
                ("tab-smileys", "😀", "Smileys & emotion"),
                ("tab-people", "👍", "People & gestures"),
                ("tab-nature", "🌿", "Animals & nature"),
                ("tab-food", "🍕", "Food & drink"),
                ("tab-travel", "🚀", "Activities & travel"),
                ("tab-objects", "💡", "Objects & symbols"),
                ("tab-flags", "🏁", "Flags"),
            ];
            for (i, ((id, glyph, label), cells)) in CATS.into_iter().zip(buckets).enumerate() {
                let _ = i;
                if cells.is_empty() {
                    continue;
                }
                tabs.push(CategoryTab { id, glyph, label, row: rows.len() });
                rows.push(Row::Header(label));
                push_grid(&mut rows, cells);
            }
        }

        self.rows = Rc::new(rows);
        self.tabs = tabs;
    }

    fn render_hover_editor(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        let realm = self.session.read(cx).account.realm.clone();
        let quick = settings::effective(cx, Some(&realm)).quick_reactions;
        let is_default = quick == QuickReaction::defaults();
        let count = quick.len();
        let images = self.session.read(cx).images.clone();
        let realm_emoji = self.session.read(cx).state.realm_emoji.clone();

        let chips: Vec<_> = quick
            .into_iter()
            .enumerate()
            .map(|(i, q)| {
                let q_rm = q.clone();
                let realm = realm.clone();
                let tip = SharedString::from(format!(":{}: — click to remove", q.name));
                let tt = t.clone();
                let content: AnyElement = if q.kind == "unicode_emoji" {
                    div().text_size(px(16.)).child(q.glyph().unwrap_or_else(|| format!(":{}:", q.name))).into_any_element()
                } else if let Some(re) = realm_emoji.get(&q.code) {
                    match images.update(cx, |im, cx| im.get(&re.source_url, cx)) {
                        ImgState::Ready(im) => img(ImageSource::Render(im))
                            .id(("hover-edit-img", i))
                            .size(px(18.))
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                        _ => div().text_size(px(11.)).text_color(t.muted).child(format!(":{}:", q.name)).into_any_element(),
                    }
                } else {
                    div().text_size(px(11.)).text_color(t.muted).child(format!(":{}:", q.name)).into_any_element()
                };
                div()
                    .id(("hover-chip", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .h(px(26.))
                    .px_1p5()
                    .rounded(px(6.))
                    .bg(t.input_bg)
                    .border_1()
                    .border_color(t.border)
                    .hover(|s| s.border_color(t.danger))
                    .cursor_pointer()
                    .child(content)
                    .child(icons::icon("x", 11., t.faint))
                    .tooltip(move |_, cx| super::kit::tip(tip.clone(), tt.clone(), cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        settings::toggle_quick_reaction(&realm, q_rm.clone(), cx);
                    }))
            })
            .collect();

        let realm_reset = realm.clone();
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .p_2()
            .rounded(px(6.))
            .bg(t.sidebar)
            .border_1()
            .border_color(t.divider)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.fg_strong)
                            .child(format!("Hover bar ({count}/{MAX_QUICK_REACTIONS})")),
                    )
                    .when(!is_default, |d| {
                        d.child(
                            div()
                                .id("hover-edit-reset")
                                .text_color(t.muted)
                                .cursor_pointer()
                                .hover(|s| s.text_color(t.fg_strong).underline())
                                .child("Reset")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    settings::reset_quick_reactions(&realm_reset, cx);
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("hover-edit-settings")
                            .text_color(t.link)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("Settings…")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EmojiPickerEvent::OpenSettings))),
                    )
                    .child(
                        div()
                            .id("hover-edit-done")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(t.accent)
                            .text_color(white())
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .child("Done")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editing_hover = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(if count == 0 {
                div().text_size(px(12.)).text_color(t.faint).child("No hover emojis. Click any emoji below to add it.")
            } else {
                div().flex().flex_row().flex_wrap().gap_1().children(chips)
            })
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let realm = self.session.read(cx).account.realm.clone();
        let active_set: HashSet<(String, String)> = if self.editing_hover {
            settings::effective(cx, Some(&realm))
                .quick_reactions
                .into_iter()
                .map(|q| (q.kind, q.code))
                .collect()
        } else {
            match &self.mode {
                PickerMode::React { my_reactions } => my_reactions.clone(),
                PickerMode::Settings { selected, .. } => selected.iter().map(|q| (q.kind.clone(), q.code.clone())).collect(),
            }
        };
        let active_set = Rc::new(active_set);
        let rows = self.rows.clone();
        let row_count = rows.len();
        let images = self.session.read(cx).images.clone();
        let is_react = matches!(self.mode, PickerMode::React { .. });
        let editing_hover = self.editing_hover;

        let list_el: AnyElement = if row_count == 0 {
            div()
                .h(px(120.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.muted)
                .child("No matching emoji")
                .into_any_element()
        } else {
            let t_row = t.clone();
            let list_images = images.clone();
            uniform_list(
                "emoji-picker-grid",
                row_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let mut out = Vec::with_capacity(range.len());
                    for row_ix in range {
                        let el = match &rows[row_ix] {
                            Row::Header(label) => div()
                                .h(px(ROW_H))
                                .flex()
                                .items_end()
                                .pb_1()
                                .px_1()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t_row.muted)
                                .child(label.to_uppercase())
                                .into_any_element(),
                            Row::Cells(cells) => {
                                let mut line = div().h(px(ROW_H)).flex().flex_row().items_center().gap(px(2.));
                                for (col_ix, cell) in cells.iter().enumerate() {
                                    let active = active_set.contains(&(cell.kind.clone(), cell.code.clone()));
                                    let cell_click = cell.clone();
                                    let cell_hover = cell.clone();
                                    let content: AnyElement = if let Some(g) = &cell.glyph {
                                        div().text_size(px(20.)).child(g.clone()).into_any_element()
                                    } else if let Some(url) = &cell.img_url {
                                        match list_images.update(cx, |im, cx| im.get(url, cx)) {
                                            ImgState::Ready(im) => img(ImageSource::Render(im))
                                                .id(("picker-custom", row_ix * COLS + col_ix))
                                                .size(px(22.))
                                                .object_fit(ObjectFit::Contain)
                                                .into_any_element(),
                                            _ => div()
                                                .text_size(px(10.))
                                                .text_color(t_row.muted)
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(cell.name.clone())
                                                .into_any_element(),
                                        }
                                    } else {
                                        div().text_size(px(10.)).child(cell.name.clone()).into_any_element()
                                    };
                                    line = line.child(
                                        div()
                                            .id(("ep-cell", row_ix * COLS + col_ix))
                                            .size(px(CELL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(if active { t_row.reaction_mine_border } else { transparent_black() })
                                            .when(active, |d| d.bg(t_row.reaction_mine_bg))
                                            .hover(|s| s.bg(t_row.bg_selected))
                                            .cursor_pointer()
                                            .child(content)
                                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                                if *h {
                                                    if this.hovered.as_ref() != Some(&cell_hover) {
                                                        this.hovered = Some(cell_hover.clone());
                                                        cx.notify();
                                                    }
                                                } else if this.hovered.as_ref() == Some(&cell_hover) {
                                                    this.hovered = None;
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pick_cell(cell_click.clone(), cx);
                                            })),
                                    );
                                }
                                line.into_any_element()
                            }
                        };
                        out.push(el);
                    }
                    let _ = this;
                    out
                }),
            )
            .h(px(252.))
            .w_full()
            .track_scroll(&self.scroll)
            .into_any_element()
        };

        let preview_cell = self.hovered.clone().or_else(|| {
            (!self.input.read(cx).value().trim().is_empty()).then(|| self.first_cell()).flatten()
        });
        let preview: AnyElement = match preview_cell {
            Some(c) => {
                let lead: AnyElement = if let Some(g) = c.glyph {
                    div().text_size(px(16.)).child(g).into_any_element()
                } else if let Some(url) = c.img_url {
                    match images.update(cx, |im, cx| im.get(&url, cx)) {
                        ImgState::Ready(im) => img(ImageSource::Render(im))
                            .id("picker-preview-img")
                            .size(px(16.))
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                        _ => div().into_any_element(),
                    }
                } else {
                    div().into_any_element()
                };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(lead)
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.))
                            .text_color(t.muted)
                            .child(format!(":{}:", c.name)),
                    )
                    .into_any_element()
            }
            None => div()
                .text_size(px(12.))
                .text_color(t.faint)
                .child(if editing_hover { "Click emojis to add or remove" } else { "Pick an emoji" })
                .into_any_element(),
        };

        let tabs_bar = (!self.tabs.is_empty()).then(|| {
            div().flex().flex_row().items_center().gap_0p5().pb_1().border_b_1().border_color(t.divider).children(
                self.tabs.iter().map(|tab| {
                    let row = tab.row;
                    let tip = SharedString::from(tab.label);
                    let tt = t.clone();
                    div()
                        .id(tab.id)
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(15.))
                        .hover(|s| s.bg(t.bg_selected))
                        .child(tab.glyph)
                        .tooltip(move |_, cx| super::kit::tip(tip.clone(), tt.clone(), cx))
                        .on_click(cx.listener(move |this, _, _, _| {
                            this.scroll.scroll_to_item(row, ScrollStrategy::Top);
                        }))
                }),
            )
        });

        div()
            .id("emoji-picker")
            .key_context("TextField")
            .occlude()
            .w(px(304.))
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.popover)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, _: &FieldEscape, _, cx| {
                if this.editing_hover {
                    this.editing_hover = false;
                    cx.notify();
                } else {
                    cx.emit(EmojiPickerEvent::Dismiss);
                }
            }))
            .child(Input::new(&self.input))
            .when(editing_hover, |d| d.child(self.render_hover_editor(cx)))
            .children(tabs_bar)
            .child(list_el)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(t.divider)
                    .child(div().flex_1().min_w_0().child(preview))
                    .when(is_react && !editing_hover, |d| {
                        let tt = t.clone();
                        d.child(
                            div()
                                .id("picker-customize-hover")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(5.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(t.muted)
                                .hover(|s| s.bg(t.bg_selected).text_color(t.fg_strong))
                                .child(icons::icon("settings-2", 13., t.icon))
                                .child("Hover bar")
                                .tooltip(move |_, cx| {
                                    super::kit::tip("Choose default hover reactions", tt.clone(), cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.editing_hover = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }
}

fn push_grid(rows: &mut Vec<Row>, cells: Vec<Cell>) {
    for chunk in cells.chunks(COLS) {
        rows.push(Row::Cells(chunk.to_vec()));
    }
}

fn strip_vs(s: &str) -> String {
    s.chars().filter(|&c| c != '\u{FE0F}').collect()
}

fn match_tier(e: &EmojiEntry, q_norm: &str, q_glyph: &str) -> Option<u8> {
    if !q_glyph.is_empty() && strip_vs(&e.glyph) == q_glyph {
        return Some(0);
    }
    if e.names.first().is_some_and(|n| n == q_norm) {
        return Some(0);
    }
    if e.names.iter().skip(1).any(|n| n == q_norm) {
        return Some(0);
    }
    if e.names.first().is_some_and(|n| n.starts_with(q_norm)) {
        return Some(1);
    }
    if e.names.iter().skip(1).any(|n| n.starts_with(q_norm)) {
        return Some(2);
    }
    if e.names.first().is_some_and(|n| n.contains(q_norm)) {
        return Some(3);
    }
    if e.names.iter().skip(1).any(|n| n.contains(q_norm)) {
        return Some(4);
    }
    None
}

/// Maps a Zulip hex emoji code's first scalar to one of 7 browsing categories:
/// 0 Smileys, 1 People & gestures, 2 Animals & nature, 3 Food & drink,
/// 4 Activities & travel, 5 Objects & symbols, 6 Flags.
fn categorize(code: &str) -> usize {
    let first = code.split('-').next().and_then(|h| u32::from_str_radix(h, 16).ok()).unwrap_or(0);
    match first {
        // Flags (regional indicators and flag bases)
        0x1F1E6..=0x1F1FF | 0x1F3F3..=0x1F3F4 => 6,
        // Smileys, faces, hearts, common reaction emotions
        0x1F600..=0x1F644
        | 0x1F910..=0x1F917
        | 0x1F920..=0x1F92F
        | 0x1F970..=0x1F97A
        | 0x1FAE0..=0x1FAEF
        | 0x1F493..=0x1F49F
        | 0x2763..=0x2764
        | 0x1F5A4
        | 0x1F90D..=0x1F90E
        | 0x1F9E1
        | 0x1FA75..=0x1FA77
        | 0x1F4AF
        | 0x1F525
        | 0x2728
        | 0x1F389..=0x1F38A
        | 0x1F479..=0x1F480
        | 0x1F48B
        | 0x1F4A4..=0x1F4AD
        | 0x2639..=0x263A => 0,
        // People, hands, gestures, body parts
        0x1F440..=0x1F478
        | 0x1F481..=0x1F487
        | 0x1F574..=0x1F576
        | 0x1F57A
        | 0x1F590..=0x1F596
        | 0x1F645..=0x1F64F
        | 0x1F90C
        | 0x1F90F
        | 0x1F918..=0x1F91F
        | 0x1F930..=0x1F93F
        | 0x1F9B0..=0x1F9BF
        | 0x1F9CC..=0x1F9DF
        | 0x1FAF0..=0x1FAF8
        | 0x261D
        | 0x270A..=0x270D => 1,
        // Animals & nature
        0x1F300..=0x1F344
        | 0x1F400..=0x1F43F
        | 0x1F54A
        | 0x1F577..=0x1F578
        | 0x1F980..=0x1F9AE
        | 0x1FAB0..=0x1FABF
        | 0x2600..=0x2604
        | 0x2614
        | 0x26A1
        | 0x2744 => 2,
        // Food & drink
        0x1F345..=0x1F37F
        | 0x1F950..=0x1F96F
        | 0x1F9C0..=0x1F9CB
        | 0x1FAD0..=0x1FADF
        | 0x2615 => 3,
        // Activities, sports, travel & places
        0x1F380..=0x1F3F2
        | 0x1F3F5..=0x1F3FF
        | 0x1F680..=0x1F6FF
        | 0x1F940..=0x1F94F
        | 0x1F9E7..=0x1F9FF
        | 0x26BD..=0x26BE
        | 0x26F0..=0x26FA
        | 0x2708 => 4,
        // Objects & symbols
        _ => 5,
    }
}

/// Curated fallback shown only before Zulip's `emoji_api.json` has loaded.
fn fallback_catalog() -> Vec<EmojiEntry> {
    const COMMON: &[(&str, &str, &[&str])] = &[
        ("+1", "1f44d", &["+1", "thumbs_up", "like"]),
        ("-1", "1f44e", &["-1", "thumbs_down"]),
        ("heart", "2764", &["heart", "love"]),
        ("joy", "1f602", &["joy", "laugh", "lol"]),
        ("tada", "1f389", &["tada", "party", "congrats"]),
        ("thinking", "1f914", &["thinking", "hmm"]),
        ("eyes", "1f440", &["eyes", "looking"]),
        ("fire", "1f525", &["fire", "lit", "hot"]),
        ("100", "1f4af", &["100", "hundred"]),
        ("rocket", "1f680", &["rocket", "launch"]),
        ("clap", "1f44f", &["clap", "applause"]),
        ("pray", "1f64f", &["pray", "thanks", "please"]),
        ("raised_hands", "1f64c", &["raised_hands", "hooray"]),
        ("wave", "1f44b", &["wave", "hello", "hi"]),
        ("check", "2705", &["check", "white_check_mark", "yes"]),
        ("cross_mark", "274c", &["cross_mark", "x", "no"]),
        ("smile", "1f604", &["smile", "happy"]),
        ("grinning", "1f600", &["grinning", "grin"]),
        ("wink", "1f609", &["wink"]),
        ("blush", "1f60a", &["blush"]),
        ("heart_eyes", "1f60d", &["heart_eyes"]),
        ("sunglasses", "1f60e", &["sunglasses", "cool"]),
        ("cry", "1f622", &["cry", "sad"]),
        ("sob", "1f62d", &["sob"]),
        ("open_mouth", "1f62e", &["open_mouth", "wow"]),
        ("scream", "1f631", &["scream"]),
        ("sweat_smile", "1f605", &["sweat_smile"]),
        ("rofl", "1f923", &["rofl"]),
        ("mind_blown", "1f92f", &["mind_blown", "exploding_head"]),
        ("partying_face", "1f973", &["partying_face"]),
        ("sparkles", "2728", &["sparkles"]),
        ("star", "2b50", &["star"]),
        ("bulb", "1f4a1", &["bulb", "idea"]),
        ("warning", "26a0", &["warning"]),
        ("question", "2753", &["question"]),
        ("exclamation", "2757", &["exclamation"]),
        ("ok_hand", "1f44c", &["ok_hand", "ok"]),
        ("muscle", "1f4aa", &["muscle", "strong"]),
        ("coffee", "2615", &["coffee"]),
        ("bug", "1f41b", &["bug"]),
    ];
    COMMON
        .iter()
        .filter_map(|(name, code, names)| {
            let glyph = puzil_render::ast::emoji_glyph(code)?;
            Some(EmojiEntry {
                name: (*name).to_string(),
                names: names.iter().map(|n| (*n).to_string()).collect(),
                code: (*code).to_string(),
                glyph,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{categorize, fallback_catalog, match_tier};

    #[test]
    fn search_ranks_exact_and_glyph_before_substring() {
        let catalog = fallback_catalog();
        let heart = catalog.iter().find(|e| e.name == "heart").unwrap();
        let heart_eyes = catalog.iter().find(|e| e.name == "heart_eyes").unwrap();
        assert_eq!(match_tier(heart, "heart", "heart"), Some(0));
        assert_eq!(match_tier(heart_eyes, "heart", "heart"), Some(1));
        assert_eq!(match_tier(heart, "❤", "❤"), Some(0), "matches glyph without variation selector");
        assert_eq!(match_tier(heart, "love", "love"), Some(0), "matches alias");
        assert_eq!(match_tier(heart, "zzzz", "zzzz"), None);
    }

    #[test]
    fn categorizes_common_blocks() {
        assert_eq!(categorize("1f602"), 0); // Smileys
        assert_eq!(categorize("1f44d"), 1); // People & gestures
        assert_eq!(categorize("1f33f"), 2); // Nature
        assert_eq!(categorize("1f355"), 3); // Food
        assert_eq!(categorize("1f680"), 4); // Travel
        assert_eq!(categorize("1f4a1"), 5); // Objects
        assert_eq!(categorize("1f1fa-1f1f8"), 6); // Flags
    }
}
