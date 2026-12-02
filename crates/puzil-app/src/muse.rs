//! Muse from the composer, for one account: whether it's offered, and the requests in
//! flight. Answers come back to this person only; nothing here posts anything.
//!
//! Sign-in is the overlay service's token (see `overlay.rs`), so Muse is offered only
//! once the overlay has signed in and `GET /me` accepts that token. `PUZIL_MUSE_TOKEN`
//! stands in for it in development (also in offline mode, against a local service).

use std::{
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::*;
use puzil_overlay::{
    CallError,
    muse::{self, Me, Status},
};
use puzil_zulip::{Client, model::TopicKey, types::MessageId};

use crate::runtime::on_tokio;

#[derive(Debug, Clone)]
pub enum Kind {
    /// A private question asked from a topic's composer.
    Ask { topic: TopicKey, question: String },
    /// An instruction to edit one of Muse's replies.
    Edit { message: MessageId },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// Not yet accepted by the server.
    Sending,
    Waiting(Status),
    Done,
    /// The server refused it, or Muse produced nothing.
    Failed(String),
    /// The answer was deleted on the server (24 h after the request).
    Expired,
}

impl Phase {
    pub fn working(&self) -> bool {
        matches!(self, Phase::Sending | Phase::Waiting(_))
    }
}

#[derive(Clone)]
pub struct Request {
    pub local: u64,
    pub kind: Kind,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub phase: Phase,
    /// The answer (an ask), or Muse's note on an edit (often none).
    pub answer: Option<String>,
    /// The answer as Zulip renders it, once it has: drawn like a message.
    pub html: Option<String>,
    /// For an edit: whether Muse changed the message.
    pub edited: bool,
}

/// What changed, for views.
#[derive(Default)]
pub struct MuseChanged {
    /// Messages whose edit status (the note under them) changed.
    pub edits: HashSet<MessageId>,
}

pub struct Muse {
    zulip: Client,
    overlay: Option<Entity<crate::overlay::Overlay>>,
    client: Option<muse::Muse>,
    /// Set once `GET /me` accepted our token: the feature is on.
    pub me: Option<Me>,
    pub requests: Vec<Request>,
    next: u64,
    checking: bool,
    _recheck: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Rc<MuseChanged>> for Muse {}

/// While the service isn't there (or refuses us), how long before asking again. The
/// feature is new: it may be deployed while Puzil runs.
const RECHECK: Duration = Duration::from_secs(10 * 60);
/// Unfinished requests a person may have at once (the server's limit too).
pub const MAX_UNFINISHED: usize = 2;

impl Muse {
    pub fn new(zulip: Client, overlay: Option<Entity<crate::overlay::Overlay>>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![];
        if let Some(o) = &overlay {
            subs.push(cx.subscribe(o, |this, _, ch: &Rc<crate::overlay::OverlayChanged>, cx| {
                if ch.status {
                    this.check(cx);
                }
            }));
        }
        let mut this = Self { zulip, overlay, client: None, me: None, requests: vec![], next: 1, checking: false, _recheck: None, _subs: subs };
        this.check(cx);
        this
    }

    pub fn available(&self) -> bool {
        self.me.is_some()
    }

    pub fn muse_user_id(&self) -> Option<u64> {
        self.me.as_ref().map(|m| m.muse_user_id)
    }

    fn token(&self, cx: &App) -> Option<String> {
        if let Ok(t) = std::env::var("PUZIL_MUSE_TOKEN") {
            return Some(t);
        }
        self.overlay.as_ref()?.read(cx).token()
    }

    /// Asks `GET /me` whether the current token opens Muse.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        let Some(token) = self.token(cx) else {
            self.client = None;
            if self.me.take().is_some() {
                cx.notify();
            }
            return;
        };
        let client = muse::Muse::new(token);
        self.checking = true;
        let c = client.clone();
        cx.spawn(async move |this, cx| {
            let r = on_tokio(async move { c.me().await }).await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                match r {
                    Ok(me) => {
                        tracing::info!("Muse compose is available");
                        this.client = Some(client);
                        this.me = Some(me);
                        this._recheck = None;
                    }
                    Err(e) => {
                        tracing::info!("Muse compose not available: {e}");
                        this.client = None;
                        this.me = None;
                        this._recheck = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(RECHECK).await;
                            let _ = this.update(cx, |this, cx| this.check(cx));
                        }));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn unfinished(&self) -> usize {
        self.requests.iter().filter(|r| r.phase.working()).count()
    }

    pub fn asks_in<'a>(&'a self, topic: &'a TopicKey) -> impl Iterator<Item = &'a Request> + 'a {
        self.requests.iter().filter(move |r| matches!(&r.kind, Kind::Ask { topic: t, .. } if t == topic))
    }

    /// The newest edit request for a message, while it's worth showing.
    pub fn edit_for(&self, id: MessageId) -> Option<&Request> {
        self.requests.iter().rev().find(|r| matches!(r.kind, Kind::Edit { message, .. } if message == id))
    }

    pub fn dismiss(&mut self, local: u64, cx: &mut Context<Self>) {
        let edits = self.edit_ids(local);
        self.requests.retain(|r| r.local != local);
        self.changed(edits, cx);
    }

    fn edit_ids(&self, local: u64) -> HashSet<MessageId> {
        self.requests
            .iter()
            .filter(|r| r.local == local)
            .filter_map(|r| match r.kind {
                Kind::Edit { message, .. } => Some(message),
                Kind::Ask { .. } => None,
            })
            .collect()
    }

    fn changed(&self, edits: HashSet<MessageId>, cx: &mut Context<Self>) {
        cx.emit(Rc::new(MuseChanged { edits }));
        cx.notify();
    }

    /// Sends a question. `draft` and `selected` go along as context (ids, not text, for the
    /// messages: Muse reads them itself).
    pub fn ask(&mut self, topic: TopicKey, topic_name: String, question: String, draft: String, selected: Vec<MessageId>, cx: &mut Context<Self>) -> u64 {
        let kind = Kind::Ask { topic: topic.clone(), question: question.clone() };
        self.start(kind, cx, move |c| async move { c.ask(topic.stream_id, &topic_name, &question, &draft, &selected).await })
    }

    pub fn edit(&mut self, message: MessageId, instruction: String, cx: &mut Context<Self>) -> u64 {
        let kind = Kind::Edit { message };
        self.start(kind, cx, move |c| async move { c.edit(message, &instruction).await })
    }

    fn start<F, Fut>(&mut self, kind: Kind, cx: &mut Context<Self>, send: F) -> u64
    where
        F: FnOnce(muse::Muse) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<String, CallError>> + Send + 'static,
    {
        let local = self.next;
        self.next += 1;
        let edit = match &kind {
            Kind::Edit { message, .. } => Some(*message),
            Kind::Ask { .. } => None,
        };
        let phase = if self.unfinished() >= MAX_UNFINISHED {
            Phase::Failed(format!("Muse is already working on {MAX_UNFINISHED} of your requests. Wait for one to finish."))
        } else if self.client.is_none() {
            Phase::Failed("Muse isn't available right now.".into())
        } else {
            Phase::Sending
        };
        let finished = (!phase.working()).then(Instant::now);
        self.requests.push(Request { local, kind, started: Instant::now(), finished, phase: phase.clone(), answer: None, html: None, edited: false });
        self.changed(edit.into_iter().collect(), cx);
        if phase != Phase::Sending {
            return local;
        }
        let client = self.client.clone().expect("checked above");
        cx.spawn(async move |this, cx| {
            let c = client.clone();
            let r = on_tokio(async move { send(c).await }).await;
            let id = match r {
                Ok(id) => id,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.fail(local, &e, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| this.set_phase(local, Phase::Waiting(Status::Queued), cx));
            let mut polls = 0;
            loop {
                cx.background_executor().timer(muse::poll_delay(polls)).await;
                polls += 1;
                // Dismissed: stop asking.
                if this.update(cx, |this, _| this.requests.iter().any(|r| r.local == local)).ok() != Some(true) {
                    return;
                }
                let (c, rid) = (client.clone(), id.clone());
                match on_tokio(async move { c.request(&rid).await }).await {
                    Ok(r) if r.status.finished() => {
                        let _ = this.update(cx, |this, cx| this.finish(local, r, cx));
                        return;
                    }
                    Ok(r) => {
                        let _ = this.update(cx, |this, cx| this.set_phase(local, Phase::Waiting(r.status), cx));
                    }
                    // A dropped connection: keep polling (backed off).
                    Err(CallError::Unreachable) => {}
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| this.fail(local, &e, cx));
                        return;
                    }
                }
            }
        })
        .detach();
        local
    }

    fn get(&mut self, local: u64) -> Option<&mut Request> {
        self.requests.iter_mut().find(|r| r.local == local)
    }

    fn set_phase(&mut self, local: u64, phase: Phase, cx: &mut Context<Self>) {
        let Some(r) = self.get(local) else { return };
        if r.phase == phase {
            return;
        }
        if !phase.working() {
            r.finished = Some(Instant::now());
        }
        r.phase = phase;
        let edits = self.edit_ids(local);
        self.changed(edits, cx);
    }

    fn fail(&mut self, local: u64, e: &CallError, cx: &mut Context<Self>) {
        let why = match e {
            CallError::Unreachable => "Muse can't be reached.".to_string(),
            CallError::Unauthorized => {
                // The overlay token stopped working: check again (the overlay signs in anew).
                self.me = None;
                "Muse no longer accepts our sign-in.".to_string()
            }
            CallError::Refused(d) => d.clone(),
            CallError::Decode(d) => format!("Muse sent something Puzil doesn't understand ({d})."),
        };
        self.set_phase(local, Phase::Failed(why), cx);
    }

    fn finish(&mut self, local: u64, r: muse::Request, cx: &mut Context<Self>) {
        let Some(req) = self.get(local) else { return };
        req.answer = r.answer.filter(|a| !a.trim().is_empty());
        req.edited = r.edited.unwrap_or(false);
        let phase = match r.status {
            Status::Done => Phase::Done,
            Status::Expired => Phase::Expired,
            _ => Phase::Failed("Muse produced nothing. Ask again.".into()),
        };
        let render = matches!(req.kind, Kind::Ask { .. }).then(|| req.answer.clone()).flatten();
        self.set_phase(local, phase, cx);
        // Zulip renders the answer's Markdown (math, code, links) as it would a message.
        // Nothing is posted: `/messages/render` only returns HTML.
        if let Some(answer) = render {
            let zulip = self.zulip.clone();
            cx.spawn(async move |this, cx| {
                let r = on_tokio(async move { zulip.post_value("messages/render", &[("content", answer)]).await }).await;
                let html = match r {
                    Ok(v) => v["rendered"].as_str().map(str::to_string),
                    Err(e) => {
                        tracing::info!("couldn't render Muse's answer: {e}");
                        None
                    }
                };
                let _ = this.update(cx, |this, cx| {
                    if let (Some(req), Some(h)) = (this.get(local), html) {
                        req.html = Some(h);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
}
