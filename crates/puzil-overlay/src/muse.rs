//! Muse from the composer: ask Muse privately while drafting, or have Muse edit one of its
//! replies. Spoken as Garrett's `muse-compose-api.md` describes it.
//!
//! Sign-in is the overlay service's token, sent as a Bearer token. The client sends ids for
//! the topic and any selected messages; Muse reads them itself under the asker's access, so
//! the question and the draft are the only message text that leaves the client.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{CallError, Service};

pub const DEFAULT_SERVICE: &str = "https://mcp.iliad.ac/muse/compose";

pub fn service_url() -> String {
    std::env::var("PUZIL_MUSE_SERVICE").unwrap_or_else(|_| DEFAULT_SERVICE.into())
}

/// The server's limits (⚙ in the doc; the server enforces them too).
pub const MAX_QUESTION: usize = 4000;
pub const MAX_DRAFT: usize = 10000;
pub const MAX_SELECTED: usize = 5;
pub const MAX_INSTRUCTION: usize = 2000;

#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    pub user_id: u64,
    /// Muse's own Zulip account: its messages are the ones that can be edited.
    pub muse_user_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed,
    Expired,
}

impl Status {
    pub fn finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Expired)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    pub id: String,
    pub status: Status,
    /// Markdown when an ask is done; for an edit, Muse's private note (usually none).
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub edited: Option<bool>,
}

#[derive(Clone)]
pub struct Muse {
    service: Service,
    token: String,
}

impl Muse {
    pub fn new(token: String) -> Self {
        Self { service: Service::new(service_url()), token }
    }

    async fn call<T: serde::de::DeserializeOwned>(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<T, CallError> {
        let r = self.service.request(method, path, body.as_ref(), Some(&self.token)).await;
        match r.status {
            0 => Err(CallError::Unreachable),
            401 => Err(CallError::Unauthorized),
            s if s >= 400 => Err(CallError::Refused(match &r.body["detail"] {
                Value::String(d) => d.clone(),
                _ => format!("Muse answered {s}"),
            })),
            _ => serde_json::from_value(r.body).map_err(|e| CallError::Decode(e.to_string())),
        }
    }

    /// Checks the token; `Refused` (404 included) means the feature isn't there for us.
    pub async fn me(&self) -> Result<Me, CallError> {
        self.call(reqwest::Method::GET, "/me", None).await
    }

    /// Returns the request id; poll [`Muse::request`] with it.
    pub async fn ask(&self, stream_id: u64, topic: &str, question: &str, draft: &str, selected: &[u64]) -> Result<String, CallError> {
        let mut body = json!({"stream_id": stream_id, "topic": topic, "question": question});
        if !draft.trim().is_empty() {
            body["draft"] = json!(draft);
        }
        if !selected.is_empty() {
            body["selected_message_ids"] = json!(selected);
        }
        let r: Request = self.call(reqwest::Method::POST, "/ask", Some(body)).await?;
        Ok(r.id)
    }

    pub async fn edit(&self, message_id: u64, instruction: &str) -> Result<String, CallError> {
        let r: Request = self.call(reqwest::Method::POST, "/edit", Some(json!({"message_id": message_id, "instruction": instruction}))).await?;
        Ok(r.id)
    }

    pub async fn request(&self, id: &str) -> Result<Request, CallError> {
        self.call(reqwest::Method::GET, &format!("/requests/{id}"), None).await
    }
}

/// How long to wait before polling a request again: every 2–3 s at first, backing off to 10.
pub fn poll_delay(polls: u32) -> std::time::Duration {
    std::time::Duration::from_secs(match polls {
        0..=4 => 2,
        5..=9 => 3,
        10..=14 => 5,
        _ => 10,
    })
}

/// Iliad's labels for AI-written text a person posts (⚫ is Muse's own and never offered).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Label {
    /// Posted unread.
    #[default]
    Red,
    /// Read, not verified.
    Yellow,
    /// Endorsed.
    Green,
}

impl Label {
    pub const ALL: [Label; 3] = [Label::Red, Label::Yellow, Label::Green];

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Red => "🔴",
            Self::Yellow => "🟡",
            Self::Green => "🟢",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::Red => "Posted unread",
            Self::Yellow => "Read, not verified",
            Self::Green => "Endorsed",
        }
    }
}

/// An answer as the asker posts it: a spoiler labelled with who asked, whose title is the
/// answer's first line. The fence is longer than any run of backticks inside.
pub fn wrap_answer(answer: &str, label: Label, asker: &str) -> String {
    let answer = answer.trim();
    let mut longest = 0;
    let mut run = 0;
    for c in answer.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    let first = answer.lines().map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' '])).find(|l| !l.is_empty()).unwrap_or("");
    let title = crate::shorten(&first.replace('|', "/"), 60);
    format!("{fence}spoiler {} Muse, via {asker} | {title}\n{answer}\n{fence}", label.glyph())
}

/// The text of each top-level quote in an answer's Markdown, in order: runs of `>` lines
/// (with lazy continuation lines) and Zulip's ```` ```quote ```` fences. Nested quotes stay
/// inside their outer one, with one `>` taken off; quotes in lists or code don't count.
pub fn quotes(md: &str) -> Vec<String> {
    fn quoted(l: &str) -> Option<&str> {
        let t = l.trim_start_matches(' ');
        (l.len() - t.len() <= 3).then_some(t)?.strip_prefix('>').map(|r| r.strip_prefix(' ').unwrap_or(r))
    }
    fn fence(l: &str) -> Option<(char, usize, &str)> {
        let t = l.trim_start_matches(' ');
        if l.len() - t.len() > 3 {
            return None;
        }
        let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
        let n = t.chars().take_while(|x| *x == c).count();
        (n >= 3).then(|| (c, n, t[n..].trim()))
    }
    let mut out = Vec::new();
    let mut cur: Option<Vec<&str>> = None;
    let mut lines = md.lines();
    while let Some(l) = lines.next() {
        if let Some(q) = quoted(l) {
            cur.get_or_insert_with(Vec::new).push(q);
            continue;
        }
        if let Some(q) = cur.take() {
            if !l.trim().is_empty() && fence(l).is_none() {
                // A lazy continuation of the quote's paragraph.
                let mut q = q;
                q.push(l.trim_start());
                cur = Some(q);
                continue;
            }
            out.push(q.join("\n"));
        }
        if let Some((c, n, info)) = fence(l) {
            let mut body = Vec::new();
            for l in lines.by_ref() {
                if fence(l).is_some_and(|(c2, n2, rest)| c2 == c && n2 >= n && rest.is_empty()) {
                    break;
                }
                body.push(l);
            }
            if info == "quote" {
                out.push(body.join("\n"));
            }
        }
    }
    if let Some(q) = cur {
        out.push(q.join("\n"));
    }
    out.into_iter().map(|q| q.trim().to_string()).filter(|q| !q.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_quotes() {
        let md = "Try:\n\n> First line\n> second.\n\nOr\n> lazy\ncontinued\n\n```\n> not a quote\n```\n\n```quote\nFenced.\n```\n- > in a list\n>> nested\n";
        assert_eq!(quotes(md), ["First line\nsecond.", "lazy\ncontinued", "Fenced.", "> nested"]);
        assert!(quotes("No quotes here.").is_empty());
    }

    #[test]
    fn wraps_answers() {
        assert_eq!(wrap_answer("  Two latents.\nMore.  ", Label::Red, "Ada"), "```spoiler 🔴 Muse, via Ada | Two latents.\nTwo latents.\nMore.\n```");
        let code = wrap_answer("## Code\n```rust\nfn x() {}\n```", Label::Yellow, "A");
        assert!(code.starts_with("````spoiler 🟡 Muse, via A | Code\n"));
        assert!(code.ends_with("\n````"));
        assert!(wrap_answer("a | b", Label::Green, "A").starts_with("```spoiler 🟢 Muse, via A | a / b\n"));
    }

    #[test]
    fn backs_off() {
        assert_eq!(poll_delay(0).as_secs(), 2);
        assert_eq!(poll_delay(7).as_secs(), 3);
        assert_eq!(poll_delay(40).as_secs(), 10);
    }
}
