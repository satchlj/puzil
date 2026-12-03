//! The right-click menu on a message (reply and thread, edit, copy, mark unread, delete), and
//! the small reaction picker behind a reaction row's add button.

use std::collections::HashSet;

use gpui_kit::*;
use puzil_render::MessageAst;
use puzil_zulip::types::MessageId;

use super::{Conversation, ConversationEvent};
use crate::{
    icons,
    ui::emoji_picker::{EmojiPicker, EmojiPickerEvent, PickerMode},
};

impl Conversation {
    pub(super) fn open_menu(&mut self, id: MessageId, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some((id, at));
        cx.notify();
    }

    pub(super) fn open_picker(&mut self, id: MessageId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let my_reactions: HashSet<(String, String)> = {
            let s = self.session.read(cx);
            s.state
                .messages
                .get(&id)
                .map(|m| {
                    m.reactions
                        .iter()
                        .filter(|r| r.user_id == s.state.me)
                        .map(|r| (r.reaction_type.clone(), r.emoji_code.clone()))
                        .collect()
                })
                .unwrap_or_default()
        };
        let (session, theme) = (self.session.clone(), self.theme.clone());
        let picker = cx.new(|cx| EmojiPicker::new(session, theme, PickerMode::React { my_reactions }, window, cx));
        let sub = cx.subscribe(&picker, move |this, _, e: &EmojiPickerEvent, cx| match e {
            EmojiPickerEvent::Picked(e) => {
                let mine = {
                    let s = this.session.read(cx);
                    s.state.messages.get(&id).is_some_and(|m| {
                        m.reactions
                            .iter()
                            .any(|r| r.user_id == s.state.me && r.reaction_type == e.kind && r.emoji_code == e.code)
                    })
                };
                this.close_picker(cx);
                this.toggle_reaction(id, e.name.clone(), e.code.clone(), e.kind.clone(), mine, cx);
            }
            EmojiPickerEvent::OpenSettings => {
                this.close_picker(cx);
                cx.emit(ConversationEvent::OpenSettings(crate::ui::settings_view::Section::Messages));
            }
            EmojiPickerEvent::Dismiss => this.close_picker(cx),
        });
        self.picker = Some((id, at, picker, sub));
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at, picker, _) = self.picker.as_ref()?;
        let (id, at, picker) = (*id, *at, picker.clone());
        let wrap = div()
            .id("reaction-picker-wrap")
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_picker(cx)))
            .child(picker);
        let wrap = super::super::motion::pop_in(("picker-in", id as usize), wrap);
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(wrap)).with_priority(1).into_any_element())
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    /// Marks this message and everything after it in the conversation unread, and stops
    /// marking them read again until the conversation is reopened (as Zulip's web app does).
    fn mark_unread_from(&mut self, id: MessageId, cx: &mut Context<Self>) {
        self.read_paused = true;
        let ids: Vec<MessageId> = self.shown_ids().into_iter().filter(|m| *m >= id).collect();
        self.session.update(cx, |s, cx| {
            s.call(cx, move |c| async move { c.update_flags(&ids, false, "read").await }, |_, e, _| tracing::warn!("mark unread failed: {e}"))
        });
    }

    pub(super) fn render_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.menu?;
        let t = self.theme.clone();
        let (info, text, link, topic, can_move, can_delete) = {
            let s = self.session.read(cx);
            let m = s.state.messages.get(&id)?;
            let link = m.stream_id.map(|sid| puzil_overlay::message_link(&s.account.realm, sid, &m.subject, id));
            let topic = m.stream_id.map(|sid| puzil_zulip::model::TopicKey::new(sid, &m.subject));
            let can_move = m.stream_id.is_some_and(|sid| {
                s.state.can_move(sid, puzil_zulip::perms::Move::Topic) || s.state.can_move(sid, puzil_zulip::perms::Move::Channel)
            });
            // Others' messages: for those the organization or the channel lets delete any.
            let can_delete = m.stream_id.is_some_and(|sid| {
                s.state.in_setting(&s.state.realm.perms.can_delete_any_message_group, s.state.me)
                    || s.state.streams.get(&sid).is_some_and(|st| s.state.in_setting(&st.can_delete_any_message_group, s.state.me))
            });
            (self.info(m, cx), MessageAst::from_html(&m.content).plain_text(), link, topic, can_move, can_delete)
        };
        let item = |key: &'static str, label: &'static str, ic: &'static str, danger: bool| {
            let fg = if danger { t.danger } else { t.fg };
            div()
                .id(key)
                .group(key)
                .flex()
                .flex_row()
                .items_center()
                .h(px(32.))
                .px_2()
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .hover(|s| s.bg(if danger { t.danger } else { t.accent }).text_color(white()))
                .child(div().flex_1().child(label))
                .child(icons::icon(ic, 16., fg).group_hover(key, |s| s.text_color(white())))
        };
        let sep = || div().h(px(1.)).mx_1().my_1().bg(t.divider);
        let mut menu = div()
            .id("message-menu")
            .occlude()
            .w(px(220.))
            .p_1p5()
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(t.border)
            .bg(t.popover)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)));

        let mut actions = 1;
        menu = menu.child(item("menu-react", "Add reaction", "face-slightly-smiling-plus", false).on_click(cx.listener(
            move |this, _, w, cx| {
                this.close_menu(cx);
                this.open_picker(id, at, w, cx)
            },
        )));

        if info.stream_id.is_none() {
            let i2 = info.clone();
            menu = menu.child(item("menu-reply", "Reply", "corner-up-left", false).on_click(cx.listener(move |this, _, w, cx| {
                this.close_menu(cx);
                this.start_reply(&i2, w, cx)
            })));
            actions += 1;
        }
        if info.stream_id.is_some() && self.overlay.is_some() {
            let i2 = info.clone();
            menu = menu
                .child(item("menu-reply", "Reply", "corner-up-left", false).on_click(cx.listener(move |this, _, w, cx| {
                    this.close_menu(cx);
                    this.start_reply(&i2, w, cx)
                })))
                .child(item("menu-thread", "Start thread", "messages-square", false).on_click(cx.listener(move |this, _, w, cx| {
                    this.close_menu(cx);
                    this.ask_thread(id, w, cx)
                })));
            actions += 2;
        }
        // Muse: give this message to Muse as context, or have Muse edit its own reply.
        if self.muse_can_edit(&info, cx) {
            menu = menu.child(item("menu-muse-edit", "Ask Muse to edit…", "bot-message-square", false).on_click(cx.listener(move |this, _, w, cx| {
                this.close_menu(cx);
                this.composer.update(cx, |c, cx| c.start_muse_edit(id, w, cx));
            })));
            actions += 1;
        }
        if self.muse_can_ask_about(&info, cx) {
            menu = menu.child(item("menu-muse-ask", "Ask Muse about this", "bot-message-square", false).on_click(cx.listener(move |this, _, w, cx| {
                this.close_menu(cx);
                let label = this.muse_context_label(id, cx);
                this.composer.update(cx, |c, cx| c.add_muse_context(id, label, w, cx));
            })));
            actions += 1;
        }
        if info.mine {
            menu = menu.child(item("menu-edit", "Edit message", "pencil", false).on_click(cx.listener(move |this, _, w, cx| {
                this.close_menu(cx);
                this.composer.update(cx, |c, cx| c.start_edit(id, w, cx));
            })));
            actions += 1;
        }
        if actions > 0 {
            menu = menu.child(sep());
        }
        menu = menu.child(item("menu-copy", "Copy text", "copy", false).on_click(cx.listener(move |this, _, _, cx| {
            this.close_menu(cx);
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })));
        if let Some(link) = link {
            menu = menu.child(item("menu-link", "Copy message link", "link", false).on_click(cx.listener(move |this, _, _, cx| {
                this.close_menu(cx);
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
            })));
        }
        menu = menu.child(item("menu-unread", "Mark unread", "mail", false).on_click(cx.listener(move |this, _, _, cx| {
            this.close_menu(cx);
            this.mark_unread_from(id, cx)
        })));
        if let (Some(k), true) = (topic, can_move) {
            menu = menu.child(item("menu-move", "Move messages…", "folder-input", false).on_click(cx.listener(move |this, _, _, cx| {
                this.close_menu(cx);
                cx.emit(super::ConversationEvent::Move(crate::ui::move_dialog::MoveMode::Messages(id), k.clone(), id));
            })));
        }
        if info.mine || can_delete {
            menu = menu.child(sep()).child(item("menu-delete", "Delete message", "trash", true).on_click(cx.listener(
                move |this, _, w, cx| {
                    this.close_menu(cx);
                    this.delete(id, w, cx)
                },
            )));
        }
        let _ = window;
        let menu = super::super::motion::pop_in(("menu-in", id as usize), menu);
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(1).into_any_element())
    }

    /// The header's ⋯ menu for the open topic: rename, move, resolve, delete, channel settings.
    pub(super) fn render_topic_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use puzil_zulip::{model::Conv, perms::Move};

        use crate::ui::{conversation::ConversationEvent, kit, move_dialog::MoveMode};
        let at = self.topic_menu?;
        let super::Target::Conv(Conv::Topic(k)) = &self.target else { return None };
        let k = k.clone();
        let t = self.theme.clone();
        let s = self.session.read(cx);
        let sid = k.stream_id;
        // Requests take the server's name (`""` for general chat); prompts show the label.
        let name = s.state.topic_name(&k);
        let display = s.state.topic_display(&k);
        let anchor = s.conv_ids(&Conv::Topic(k.clone())).last().copied();
        let (can_rename, can_move_out, can_resolve, can_delete) = (
            s.state.can_move(sid, Move::Topic),
            s.state.can_move(sid, Move::Channel),
            !name.is_empty() && s.state.can_resolve(sid),
            s.state.can_delete_topic(sid),
        );
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.topic_menu = None;
            cx.notify();
        };
        let mut menu = kit::menu(&t, "topic-menu", 220.).on_mouse_down_out(cx.listener(move |this, _, _, cx| {
            this.topic_menu_closed = Some(std::time::Instant::now());
            close(this, cx)
        }));
        let mut any = false;
        if let Some(anchor) = anchor {
            if can_rename {
                let k2 = k.clone();
                menu = menu.child(kit::menu_item(&t, "tm-rename", "Rename topic…", false).on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    cx.emit(ConversationEvent::Move(MoveMode::Rename, k2.clone(), anchor));
                })));
            }
            if can_rename || can_move_out {
                let k2 = k.clone();
                menu = menu.child(kit::menu_item(&t, "tm-move", "Move topic…", false).on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    cx.emit(ConversationEvent::Move(MoveMode::Topic, k2.clone(), anchor));
                })));
            }
            if can_resolve {
                let resolved = name.starts_with(puzil_overlay::RESOLVED_PREFIX);
                let to = if resolved { puzil_overlay::unresolved(&name).to_string() } else { format!("{}{name}", puzil_overlay::RESOLVED_PREFIX) };
                let label = if resolved { "Mark as unresolved" } else { "Mark as resolved" };
                menu = menu.child(kit::menu_item(&t, "tm-resolve", label, false).on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    let to = to.clone();
                    this.session.update(cx, |s, cx| {
                        s.call(cx, move |c| async move { c.rename_topic(anchor, &to).await }, |_, e, _| tracing::warn!("resolving failed: {e}"))
                    });
                })));
            }
            any = can_rename || can_move_out || can_resolve;
        }
        if can_delete {
            let (topic, display) = (name.clone(), display.clone());
            menu = menu.child(kit::separator(&t)).child(
                kit::menu_item(&t, "tm-delete", "Delete topic…", false).text_color(t.danger).on_click(cx.listener(move |this, _, window, cx| {
                    close(this, cx);
                    crate::ui::sidebar_menu::delete_topic(this.session.clone(), sid, topic.clone(), &display, window, cx);
                })),
            );
            any = true;
        }
        if any {
            menu = menu.child(kit::separator(&t));
        }
        menu = menu.child(kit::menu_item(&t, "tm-settings", "Channel settings", false).on_click(cx.listener(move |this, _, _, cx| {
            close(this, cx);
            cx.emit(ConversationEvent::ChannelSettings(sid));
        })));
        let _ = window;
        let menu = super::super::motion::pop_in("topic-menu-in", menu);
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(1).into_any_element())
    }
}
