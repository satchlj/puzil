//! Muse in the message list: the right-click items on messages ("Ask Muse about this",
//! and "Ask Muse to edit…" on Muse's replies), and the note under a reply Muse is editing
//! at our request. The note is ours alone: nobody else sees it.

use std::{collections::HashSet, time::Duration};

use gpui_kit::{prelude::FluentBuilder as _, *};
use puzil_zulip::types::MessageId;

use super::{Conversation, Item, overlay_ui::MsgInfo};
use crate::{
    icons,
    muse::{MuseChanged, Phase},
};

impl Conversation {
    pub(super) fn muse(&self, cx: &App) -> Option<Entity<crate::muse::Muse>> {
        self.session.read(cx).muse.clone().filter(|m| m.read(cx).available())
    }

    /// Whether this message can be given to Muse as context (channel messages only).
    pub(super) fn muse_can_ask_about(&self, info: &MsgInfo, cx: &App) -> bool {
        info.stream_id.is_some() && self.muse(cx).is_some()
    }

    /// Whether to offer "Ask Muse to edit…": a reply from Muse in a channel. The server
    /// decides whether it answered us (only those can be edited) and says so if not.
    pub(super) fn muse_can_edit(&self, info: &MsgInfo, cx: &App) -> bool {
        info.stream_id.is_some() && self.muse(cx).and_then(|m| m.read(cx).muse_user_id()) == Some(info.sender_id)
    }

    /// A short label for a message given as context: "Dalcy, 9:04 AM" (or the day).
    pub(super) fn muse_context_label(&self, id: MessageId, cx: &App) -> String {
        let s = self.session.read(cx);
        let Some(m) = s.state.messages.get(&id) else { return "a message".into() };
        let first = s.state.user_name(m.sender_id).split_whitespace().next().unwrap_or("").to_string();
        let now = chrono::Utc::now().timestamp();
        let when = if crate::ui::fmt::same_day(m.timestamp, now) { crate::ui::fmt::time(m.timestamp) } else { crate::ui::fmt::day(m.timestamp) };
        format!("{first}, {when}")
    }

    pub(super) fn on_muse(&mut self, ch: &MuseChanged, cx: &mut Context<Self>) {
        self.remeasure_messages(&ch.edits);
        if self.muse(cx).is_some_and(|m| m.read(cx).requests.iter().any(|r| r.phase.working() && r.edit_of().is_some())) {
            self.muse_tick(cx);
        }
        cx.notify();
    }

    fn remeasure_messages(&mut self, ids: &HashSet<MessageId>) {
        if ids.is_empty() {
            return;
        }
        for (ix, it) in self.items.borrow().iter().enumerate() {
            if let Item::Msg { id, .. } = it
                && ids.contains(id)
            {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
    }

    /// Redraws once a second while Muse is editing a reply (the note's elapsed time).
    fn muse_tick(&mut self, cx: &mut Context<Self>) {
        if self.muse_ticking {
            return;
        }
        self.muse_ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go = this.update(cx, |this, cx| {
                    let working =
                        this.muse(cx).is_some_and(|m| m.read(cx).requests.iter().any(|r| r.phase.working() && r.edit_of().is_some()));
                    this.muse_ticking = working;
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

    /// The note under a reply we asked Muse to edit: working, refused, or Muse's own note.
    /// A finished edit needs no note: the message itself changes.
    pub(super) fn muse_note(&self, id: MessageId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let muse = self.session.read(cx).muse.clone()?;
        let r = muse.read(cx).edit_for(id)?.clone();
        let t = self.theme.clone();
        let local = r.local;
        let (text, working, danger): (String, bool, bool) = match &r.phase {
            Phase::Sending | Phase::Waiting(_) => {
                let secs = r.started.elapsed().as_secs();
                (format!("Muse is editing this at your request… {}:{:02}", secs / 60, secs % 60), true, false)
            }
            Phase::Done if r.edited && r.answer.is_none() => return None,
            Phase::Done => (r.answer.clone().map(|a| format!("Muse: {a}")).unwrap_or_else(|| "Muse left this unchanged.".into()), false, false),
            Phase::Failed(why) => (format!("Muse couldn't edit this: {why}"), false, true),
            Phase::Expired => ("Muse's note on this edit has expired.".into(), false, false),
        };
        Some(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap_1p5()
                .pt_1()
                .text_size(px(13.))
                .text_color(if danger { t.danger } else { t.muted })
                .child(div().mt(px(2.)).child(if working {
                    div().size(px(8.)).mt(px(2.)).rounded_full().bg(hsla(265. / 360., 0.35, 0.55, 1.)).into_any_element()
                } else {
                    icons::icon("bot-message-square", 13., hsla(265. / 360., 0.35, 0.55, 1.)).into_any_element()
                }))
                .child(div().flex_1().min_w_0().child(text))
                .child(div().text_size(px(12.)).text_color(t.faint).child("Only you see this"))
                .when(!working, |d| {
                    d.child(
                        div()
                            .id(("muse-note-x", id as usize))
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.6))
                            .child(icons::icon("x", 13., t.faint))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.session.read(cx).muse.clone() {
                                    m.update(cx, |m, cx| m.dismiss(local, cx));
                                }
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

impl crate::muse::Request {
    pub fn edit_of(&self) -> Option<MessageId> {
        match self.kind {
            crate::muse::Kind::Edit { message, .. } => Some(message),
            crate::muse::Kind::Ask { .. } => None,
        }
    }
}
