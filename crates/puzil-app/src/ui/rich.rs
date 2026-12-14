//! Message paragraphs: acorn-rich in Puzil's sizes and theme.

use std::rc::Rc;

use acorn_math::Engine;
pub use acorn_rich::{
    BadgeHandler, ImageLookup, LinkHandler, Paragraph, Pos, RichColors, Selection, USER_LINK, copy_text,
};
use acorn_rich::{BuildCtx as RichCtx, InlineColors};
use puzil_render::ast::Inline;

use crate::theme::Theme;

pub const FONT_SIZE: f32 = 16.;
pub const LINE_HEIGHT: f32 = 22.;
pub const UI_FONT: &str = "Figtree";
/// Big headings (welcome, sign-in): wide and heavy, where Discord uses Ginto Nord.
pub const DISPLAY_FONT: &str = "Unbounded";
pub const MONO_FONT: &str = "JetBrains Mono";

pub struct BuildCtx<'a> {
    pub theme: &'a Theme,
    pub me: u64,
    pub bold: bool,
    pub math: Option<&'a Engine>,
    pub images: Option<ImageLookup<'a>>,
}

impl BuildCtx<'_> {
    fn rich<R>(&self, f: impl FnOnce(&RichCtx) -> R) -> R {
        let me = self.me.to_string();
        let time = |ts: i64| crate::ui::fmt::datetime(ts);
        f(&RichCtx {
            colors: InlineColors::of(self.theme),
            font: UI_FONT.into(),
            code_font: acorn_rich::INLINE_MONO_FAMILY.into(),
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            me: Some(&me),
            bold: self.bold,
            color: None,
            math: self.math,
            images: self.images,
            time: Some(&time),
        })
    }
}

pub fn build(inlines: &[Inline], cx: &BuildCtx) -> Paragraph {
    cx.rich(|r| acorn_rich::build(inlines, r))
}

/// Display math on a line of its own. The flag says whether it is typeset (else it is
/// the TeX, to be shown as code).
pub fn build_display_math(tex: &str, mathml: Option<&str>, cx: &BuildCtx) -> (Paragraph, bool) {
    cx.rich(|r| {
        let (p, typeset) = acorn_rich::build_display_math(tex, mathml, r);
        (if typeset { p } else { Paragraph { line_height: 20., ..p } }, typeset)
    })
}

/// Monospace text with per-span colours (code blocks).
pub fn build_code(lines: &[Vec<(String, String)>], theme: &Theme) -> Paragraph {
    acorn_rich::build_code(lines, MONO_FONT, FONT_SIZE, 20., &|class| theme.code_color(class))
}

/// A paragraph of a message, taking part in the list's selection.
pub fn element(
    para: Rc<Paragraph>,
    msg: u64,
    para_ix: usize,
    selection: Rc<std::cell::RefCell<Selection>>,
    theme: &Theme,
    on_link: Option<LinkHandler>,
) -> acorn_rich::RichText {
    acorn_rich::RichText::new(para, Rc::new(RichColors::of(theme))).selection(selection, msg, para_ix).on_link(on_link)
}
