//! Muse in the composer: ask Muse privately while drafting (⌘J, or the Muse button), see the
//! answer in a card above the draft, and insert it as a labelled spoiler. Also the mode
//! for asking Muse to edit one of its replies. Nothing here sends a message.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    prelude::FluentBuilder as _,
    *,
};
use puzil_overlay::muse::{self as api, Label};
use puzil_render::MessageAst;
use puzil_zulip::{
    model::{Conv, TopicKey},
    types::MessageId,
};

use super::{Composer, Mode};
use crate::{
    icons,
    muse::{Kind, Phase, Request},
    ui::{
        blocks::{self, BuiltMsg, RenderCtx},
        conversation::Target,
        kit,
    },
};

/// The question field and what goes along with it.
pub(super) struct Ask {
    input: Entity<TextareaState>,
    /// Messages the user added as context: id and a short label ("Dalcy, Tue").
    selected: Vec<(MessageId, String)>,
    _sub: Subscription,
}

/// Per-composer Muse state.
#[derive(Default)]
pub(super) struct MuseUi {
    pub ask: Option<Ask>,
    /// The label picked on each answer card (🔴 by default).
    labels: HashMap<u64, Option<Label>>,
    /// Answer cards built for drawing, by request.
    built: RefCell<HashMap<u64, Rc<BuiltMsg>>>,
    /// Requests whose cards the user hid while Muse works.
    hidden: Vec<u64>,
    ticking: bool,
}

impl MuseUi {
    pub fn clear_built(&self) {
        self.built.borrow_mut().clear();
    }
}

/// Muse's purple, for its glyph and progress dots in either theme.
fn muse_color() -> Hsla {
    hsla(265. / 360., 0.35, 0.55, 1.)
}

impl Composer {
    fn muse_entity(&self, cx: &App) -> Option<Entity<crate::muse::Muse>> {
        self.session.read(cx).muse.clone().filter(|m| m.read(cx).available())
    }

    fn topic_key(&self) -> Option<&TopicKey> {
        match &self.target {
            Target::Conv(Conv::Topic(k)) => Some(k),
            _ => None,
        }
    }

    /// Whether the Muse button shows, and whether it works here (topics only).
    fn muse_button_state(&self, cx: &App) -> Option<bool> {
        self.muse_entity(cx)?;
        match &self.target {
            Target::Conv(Conv::Topic(_)) => Some(true),
            Target::Conv(Conv::Dm(_)) => Some(false),
            Target::NewTopic(_) => None,
        }
    }

    /// ⌘J and the Muse button: open the question field, or close it again.
    pub fn toggle_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.muse.ask.is_some() {
            self.close_ask(window, cx);
        } else {
            self.open_ask(window, cx);
        }
    }

    pub fn open_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.muse_button_state(cx) != Some(true) {
            return;
        }
        if matches!(self.mode, Mode::MuseEdit { .. }) {
            self.cancel_edit(window, cx);
        }
        if self.muse.ask.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx).auto_grow(1, 6).submit_on_enter(true).placeholder("Ask Muse about this topic…")
            });
            let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = e {
                    this.submit_ask(window, cx);
                }
            });
            self.muse.ask = Some(Ask { input, selected: vec![], _sub: sub });
        }
        if let Some(a) = &self.muse.ask {
            a.input.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.muse.ask = None;
        self.input.update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    /// "Ask Muse about this" on a message: adds it as context and opens the field.
    pub fn add_muse_context(&mut self, id: MessageId, label: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_ask(window, cx);
        if let Some(a) = &mut self.muse.ask
            && !a.selected.iter().any(|(i, _)| *i == id)
        {
            if a.selected.len() >= api::MAX_SELECTED {
                self.error = Some(format!("Muse takes at most {} messages as context", api::MAX_SELECTED));
            } else {
                a.selected.push((id, label));
            }
        }
        cx.notify();
    }

    fn submit_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(muse), Some(k), Some(a)) = (self.muse_entity(cx), self.topic_key().cloned(), &self.muse.ask) else {
            return;
        };
        let question = a.input.read(cx).value().trim().to_string();
        if question.is_empty() {
            return;
        }
        let draft = self.text(cx);
        if question.chars().count() > api::MAX_QUESTION {
            self.error = Some(format!("Muse takes questions of up to {} characters", api::MAX_QUESTION));
            cx.notify();
            return;
        }
        if draft.chars().count() > api::MAX_DRAFT {
            self.error = Some(format!("The draft is too long to send to Muse (over {} characters)", api::MAX_DRAFT));
            cx.notify();
            return;
        }
        let selected = a.selected.iter().map(|(id, _)| *id).collect();
        let topic_name = self.session.read(cx).state.topic_name(&k);
        muse.update(cx, |m, cx| m.ask(k, topic_name, question, draft, selected, cx));
        // Back to the draft: the answer arrives in a card while you keep typing.
        self.close_ask(window, cx);
        self.ensure_ticking(cx);
    }

    /// "Ask Muse to edit…" on one of Muse's replies: the composer takes an instruction.
    pub fn start_muse_edit(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        self.muse.ask = None;
        self.session.update(cx, |s, cx| s.stop_composing(None, cx));
        self.mode = Mode::MuseEdit { id };
        self.completion = None;
        self.set_text("", window, cx);
        self.input.update(cx, |i, cx| {
            i.set_placeholder("Tell Muse what to change…", window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn submit_muse_edit(&mut self, id: MessageId, instruction: String, window: &mut Window, cx: &mut Context<Self>) {
        if instruction.chars().count() > api::MAX_INSTRUCTION {
            self.error = Some(format!("Muse takes instructions of up to {} characters", api::MAX_INSTRUCTION));
            cx.notify();
            return;
        }
        let Some(muse) = self.muse_entity(cx) else {
            self.error = Some("Muse isn't available right now".into());
            cx.notify();
            return;
        };
        muse.update(cx, |m, cx| m.edit(id, instruction, cx));
        self.cancel_edit(window, cx);
    }

    /// Redraws once a second while a card shows Muse working (its elapsed time).
    fn ensure_ticking(&mut self, cx: &mut Context<Self>) {
        if self.muse.ticking {
            return;
        }
        self.muse.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go = this.update(cx, |this, cx| {
                    let working = this.muse_entity(cx).is_some_and(|m| m.read(cx).requests.iter().any(|r| r.phase.working()));
                    if !working {
                        this.muse.ticking = false;
                    }
                    cx.notify();
                    working
                });
                if !matches!(go, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Puts an answer, or one quote from it, into the draft: labelled, as a spoiler on lines of
    /// its own; unlabelled, as plain text at the cursor (over the selection, if any). Inserting
    /// the whole answer closes the card; a quote leaves it open for the next one.
    fn insert_answer(&mut self, local: u64, answer: String, whole: bool, window: &mut Window, cx: &mut Context<Self>) {
        let done = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if whole {
                this.dismiss(local, cx);
            }
            this.input.update(cx, |i, cx| i.focus(window, cx));
            cx.notify();
        };
        let Some(label) = self.muse.labels.get(&local).copied().unwrap_or(Some(Label::default())) else {
            self.input.update(cx, |i, cx| i.replace(answer.trim().to_string(), window, cx));
            return done(self, window, cx);
        };
        let name = {
            let s = self.session.read(cx);
            s.state.user_name(s.state.me)
        };
        let block = api::wrap_answer(&answer, label, &name);
        let text = self.text(cx);
        let cursor = self.input.read(cx).cursor().min(text.len());
        let before = &text[..cursor];
        let after = &text[cursor..];
        let lead = if before.is_empty() || before.ends_with("\n\n") {
            ""
        } else if before.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let trail = if after.is_empty() || after.starts_with('\n') { "\n" } else { "\n\n" };
        self.input.update(cx, |i, cx| i.replace(format!("{lead}{block}{trail}"), window, cx));
        done(self, window, cx);
    }

    fn dismiss(&mut self, local: u64, cx: &mut Context<Self>) {
        self.muse.labels.remove(&local);
        self.muse.built.borrow_mut().remove(&local);
        if let Some(m) = self.session.read(cx).muse.clone() {
            m.update(cx, |m, cx| m.dismiss(local, cx));
        }
    }

    // ---- Drawing ----

    /// The Muse (bot) button at the end of the composer.
    pub(super) fn render_muse_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let usable = self.muse_button_state(cx)?;
        let t = self.theme.clone();
        let on = self.muse.ask.is_some() || matches!(self.mode, Mode::MuseEdit { .. });
        let tip = if usable { format!("Ask Muse privately · {}", acorn_app::key!("J")) } else { "Muse can't read direct messages".into() };
        let tip_theme = t.clone();
        Some(
            div()
                .id("muse-button")
                .flex_none()
                .mt(px(3.))
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .when(on, |d| d.bg(t.bg_selected))
                .when(usable, |d| d.cursor_pointer().hover(|s| s.bg(t.bg_hover)))
                .when(!usable, |d| d.opacity(0.45))
                .child(icons::icon("bot-message-square", 16., if on { t.fg_strong } else { t.icon }))
                .tooltip(move |_, cx| kit::tip(tip.clone(), tip_theme.clone(), cx))
                .when(usable, |d| d.on_click(cx.listener(|this, _, window, cx| this.toggle_ask(window, cx))))
                .into_any_element(),
        )
    }

    /// The strip and question field shown while asking.
    pub(super) fn render_ask(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.muse.ask.as_ref()?;
        let t = self.theme.clone();
        let draft = !self.text(cx).trim().is_empty();
        let mut sees = vec!["this topic".to_string()];
        if draft {
            sees.push("your draft".into());
        }
        let chips = a.selected.iter().map(|(id, label)| {
            let id = *id;
            div()
                .id(("muse-chip", id as usize))
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(20.))
                .px_2()
                .rounded_full()
                .border_1()
                .border_color(t.composer_border)
                .bg(t.composer_bg)
                .text_color(t.muted)
                .child(label.clone())
                .child(
                    div()
                        .id(("muse-chip-x", id as usize))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.6))
                        .child(icons::icon("x", 11., t.faint))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(a) = &mut this.muse.ask {
                                a.selected.retain(|(i, _)| *i != id);
                            }
                            cx.notify();
                        })),
                )
        });
        let strip = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .px_1()
            .text_size(px(12.))
            .text_color(t.muted)
            .child(icons::icon("bot-message-square", 12., muse_color()))
            .child(format!("Muse sees {} · only you see the answer", sees.join(" · ")))
            .children(chips)
            .child(div().flex_1())
            // One piece, so a narrow window moves it to its own line whole.
            .child(keys_hint(&t, &[("Enter", "ask"), ("Esc", "back to your draft")]).flex_none());
        let field = div()
            .flex()
            .flex_row()
            .items_start()
            .gap_2()
            .rounded(px(8.))
            .bg(t.input_bg)
            .px_2p5()
            .py_1()
            .child(div().mt(px(5.)).child(icons::icon("bot-message-square", 15., muse_color())))
            .child(div().flex_1().min_w_0().child(Textarea::new(&a.input).appearance(false)));
        Some(div().flex().flex_col().gap_1().child(strip).child(field).into_any_element())
    }

    /// The strip shown while the composer takes an edit instruction for Muse.
    pub(super) fn render_muse_edit_strip(&self) -> Option<AnyElement> {
        if !matches!(self.mode, Mode::MuseEdit { .. }) {
            return None;
        }
        let t = &self.theme;
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1p5()
                .px_1()
                .text_size(px(12.))
                .text_color(t.muted)
                .child(icons::icon("bot-message-square", 12., muse_color()))
                .child("Asking Muse to edit its reply: say what to change ·")
                .child(keys_hint(t, &[("Enter", "send"), ("Esc", "cancel")]))
                .into_any_element(),
        )
    }

    /// Cards for this topic's questions: Muse working, or its answer.
    pub(super) fn render_muse_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Some(muse), Some(k)) = (self.session.read(cx).muse.clone(), self.topic_key().cloned()) else {
            return vec![];
        };
        let ids: Vec<u64> = muse.read(cx).asks_in(&k).map(|r| r.local).collect();
        if muse.read(cx).asks_in(&k).any(|r| r.phase.working()) {
            self.ensure_ticking(cx);
        }
        let mut out = vec![];
        for local in ids {
            let Some(r) = muse.read(cx).requests.iter().find(|r| r.local == local).cloned() else { continue };
            if r.phase.working() && self.muse.hidden.contains(&local) {
                continue;
            }
            out.push(self.card(&r, window, cx));
        }
        out
    }

    fn card(&self, r: &Request, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let local = r.local;
        let Kind::Ask { question, .. } = &r.kind else { return div().into_any_element() };
        let question = question.clone();
        let base = div()
            .id(("muse-card", local as usize))
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2p5()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.popover)
            .shadow_md();
        let top = |label: SharedString, working: bool| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1p5()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(if working {
                    div().size(px(8.)).rounded_full().bg(muse_color()).into_any_element()
                } else {
                    icons::icon("bot-message-square", 13., muse_color()).into_any_element()
                })
                .child(label)
                .child(div().flex_1())
        };
        let q = div().text_size(px(13.)).text_color(t.muted).child(question.clone());
        let el = match &r.phase {
            Phase::Sending | Phase::Waiting(_) => {
                let secs = r.started.elapsed().as_secs();
                base.child(
                    top(format!("Muse is working · {}:{:02}", secs / 60, secs % 60).into(), true).child(
                        div()
                            .id(("muse-hide", local as usize))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.text_color(t.fg))
                            .child("Hide")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.muse.hidden.push(local);
                                cx.notify();
                            })),
                    ),
                )
                .child(q)
            }
            Phase::Done => {
                let answer = r.answer.clone().unwrap_or_default();
                let label = self.muse.labels.get(&local).copied().unwrap_or(Some(Label::default()));
                let body = self.answer_body(r, window, cx);
                let mut seg = kit::segments(&t);
                // Red, yellow and green, then unlabelled (plain text, for a fix to your own draft).
                for (ix, l) in Label::ALL.into_iter().map(Some).chain([None]).enumerate() {
                    let tip_theme = t.clone();
                    let (glyph, meaning) = l.map_or(("—", "Unlabeled: plain text, as your own"), |l| (l.glyph(), l.meaning()));
                    seg = seg.child(
                        kit::segment(&t, ("muse-label", local as usize * 4 + ix), glyph, l == label, true)
                            .tooltip(move |_, cx| kit::tip(meaning, tip_theme.clone(), cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.muse.labels.insert(local, l);
                                cx.notify();
                            })),
                    );
                }
                let (a1, a2) = (answer.clone(), answer.clone());
                let q2 = question.clone();
                base.child(top("Muse · only you can see this".into(), false))
                    .child(q)
                    .child(body)
                    .child(
                        // Wraps in a narrow window rather than squeezing the label picker.
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .pt_1()
                            .child(
                                kit::primary(&t, ("muse-insert", local as usize), if api::quotes(&answer).is_empty() { "Insert" } else { "Insert all" }, !answer.is_empty())
                                    .on_click(cx.listener(move |this, _, window, cx| this.insert_answer(local, a1.clone(), true, window, cx))),
                            )
                            .child(seg.flex_none())
                            .child(kit::secondary(&t, ("muse-copy", local as usize), "Copy").on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(a2.clone()))
                            })))
                            .child(kit::secondary(&t, ("muse-again", local as usize), "Ask again").on_click(cx.listener(
                                move |this, _, window, cx| this.ask_again(local, q2.clone(), window, cx),
                            )))
                            .child(div().flex_1())
                            .child(kit::secondary(&t, ("muse-discard", local as usize), "Discard").on_click(cx.listener(move |this, _, _, cx| {
                                this.dismiss(local, cx);
                                cx.notify();
                            }))),
                    )
            }
            Phase::Failed(why) => self.closed_card(base, top("Muse couldn't answer".into(), false), q, why.clone(), local, Some(question), cx),
            Phase::Expired => {
                self.closed_card(base, top("Answer expired".into(), false), q, "Muse deletes answers after a day.".into(), local, Some(question), cx)
            }
        };
        crate::ui::motion::pop_in(("muse-card-in", local as usize), el).into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn closed_card(
        &self,
        base: Stateful<Div>,
        top: Div,
        q: Div,
        why: String,
        local: u64,
        question: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.theme;
        base.child(top)
            .child(q)
            .child(div().text_size(px(14.)).text_color(t.danger).child(why))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .pt_1()
                    .when_some(question, |d, q| {
                        d.child(kit::secondary(t, ("muse-again", local as usize), "Ask again").on_click(cx.listener(
                            move |this, _, window, cx| this.ask_again(local, q.clone(), window, cx),
                        )))
                    })
                    .child(kit::secondary(t, ("muse-discard", local as usize), "Dismiss").on_click(cx.listener(move |this, _, _, cx| {
                        this.dismiss(local, cx);
                        cx.notify();
                    }))),
            )
    }

    /// Opens the question field with this card's question, to send again (and drops the card).
    fn ask_again(&mut self, local: u64, question: String, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(local, cx);
        self.open_ask(window, cx);
        if let Some(a) = &self.muse.ask {
            a.input.update(cx, |i, cx| {
                i.set_value(question.clone(), window, cx);
                i.set_selected_range(question.len()..question.len(), cx);
            });
        }
        cx.notify();
    }

    /// The answer, drawn like a message once Zulip has rendered it (plain text until then).
    fn answer_body(&self, r: &Request, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let scroll = |inner: AnyElement| {
            div()
                .id(("muse-answer", r.local as usize))
                .max_h(px(280.))
                .overflow_y_scroll()
                .text_size(px(15.))
                .text_color(t.fg)
                .child(inner)
                .into_any_element()
        };
        let Some(html) = &r.html else {
            return scroll(div().whitespace_normal().child(r.answer.clone().unwrap_or_default()).into_any_element());
        };
        let built = {
            let mut cache = self.muse.built.borrow_mut();
            let pending = cache.get(&r.local).is_some_and(|b| !b.pending.is_empty());
            if pending {
                cache.remove(&r.local);
            }
            cache
                .entry(r.local)
                .or_insert_with(|| {
                    let me = self.session.read(cx).state.me;
                    let math = crate::math::hub(cx).read(cx).engine.clone();
                    Rc::new(blocks::build(&MessageAst::from_html(html), &t, me, Some(&math), None, None, None))
                })
                .clone()
        };
        // Each quote gets its own Insert, when the quotes found in the Markdown line up with
        // the ones drawn.
        let quotes = r.answer.as_deref().map(api::quotes).unwrap_or_default();
        let drawn = built.blocks.iter().filter(|b| matches!(b, crate::ui::blocks::BuiltBlock::Quote(_))).count();
        let on_quote = (!quotes.is_empty() && quotes.len() == drawn).then(|| {
            let (me, local) = (cx.entity().downgrade(), r.local);
            Rc::new(move |n: usize, w: &mut Window, cx: &mut App| {
                let Some(q) = quotes.get(n).cloned() else { return };
                me.update(cx, |this, cx| this.insert_answer(local, q, false, w, cx)).ok();
            }) as Rc<dyn Fn(usize, &mut Window, &mut App)>
        });
        let rc = RenderCtx {
            on_quote,
            msg: 0,
            theme: t.clone(),
            selection: Rc::default(),
            on_link: Rc::new(|url: &str, _: &mut Window, cx: &mut App| cx.open_url(url)),
            expanded: Rc::default(),
            on_toggle: Rc::new(|_, _, _, _| {}),
            images: HashMap::new(),
            on_media: Rc::new(|_, _, _| {}),
            on_attachment: Rc::new(|_, _, _, _| {}),
            downloading: Rc::default(),
            on_badge: None,
        };
        scroll(built.render(&rc).into_any_element())
    }
}

/// "Enter ask · Esc cancel", with the keys drawn as keycaps.
fn keys_hint(t: &crate::theme::Theme, keys: &[(&'static str, &'static str)]) -> Div {
    let mut d = div().flex().flex_row().items_center().gap_1();
    for (i, (key, what)) in keys.iter().enumerate() {
        if i > 0 {
            d = d.child("·");
        }
        d = d
            .child(
                div()
                    .px_1()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(t.composer_border)
                    .bg(t.composer_bg)
                    .text_size(px(11.))
                    .font_family(crate::ui::rich::MONO_FONT)
                    .child(*key),
            )
            .child(*what);
    }
    d
}
