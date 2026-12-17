//! Device transport for the explicitly opened Hub chat, independent of the local coding assistant.
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Capabilities,
    History,
    Send,
}

impl Op {
    fn wire(self) -> &'static str {
        match self {
            Self::Capabilities => "capabilities",
            Self::History => "history",
            Self::Send => "send",
        }
    }
}

#[derive(Default)]
pub struct Chat {
    pub messages: Vec<(bool, String)>,
    pub configured: bool,
    pub status: Option<&'static str>,
    pending: Option<(String, Op, Instant)>,
}

impl Chat {
    pub fn waiting(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, _, since)| since.elapsed() < Duration::from_secs(45))
    }

    pub fn timed_out(&self) -> bool {
        self.pending.is_some() && !self.waiting()
    }

    pub fn request(&mut self, id: String, op: Op, text: Option<&str>) -> Option<Value> {
        // An uncertain send must not be duplicated. A new capabilities/history handshake is explicitly reopened.
        if self.timed_out() {
            self.configured = false;
            self.pending = None;
        }
        if self.waiting() || (op != Op::Capabilities && !self.configured) {
            return None;
        }
        let mut result = json!({"t":"assistant_chat","op":op.wire(),"request_id":id});
        if op == Op::Send {
            let question = text?;
            if question.trim().is_empty() || question.len() > 4000 {
                return None;
            }
            result["text"] = json!(question);
        }
        self.pending = Some((id, op, Instant::now()));
        self.status = None;
        Some(result)
    }

    /// Returns true only once a matching capability response authorizes a history request.
    pub fn reply(&mut self, message: &Value) -> bool {
        let Some((id, op, _)) = &self.pending else {
            return false;
        };
        if message["request_id"].as_str() != Some(id) || message["t"] != "assistant_chat_result" {
            return false;
        }
        let op = *op;
        self.pending = None;
        if message["ok"] != true {
            self.status = Some(match message["error"].as_str() {
                Some("not_configured") => {
                    self.configured = false;
                    self.messages.clear();
                    "Hub chat is unavailable on this hub"
                }
                Some("forbidden") => "Hub chat is limited to devices with hub owner access.",
                Some("busy") => "Hub chat is busy. Try again later.",
                Some("provider_unavailable") => "The hub could not reach the chat provider.",
                _ => "The hub did not accept this chat request.",
            });
            return false;
        }
        if op == Op::Capabilities {
            self.configured = message["configured"] == true;
            if !self.configured {
                self.status = Some("Hub chat is unavailable on this hub");
            }
            return self.configured;
        }
        if let Some(messages) = message["messages"].as_array() {
            self.messages = messages
                .iter()
                .rev()
                .take(20)
                .rev()
                .filter_map(|item| {
                    let user = match item["role"].as_str()? {
                        "user" => true,
                        "assistant" => false,
                        _ => return None,
                    };
                    Some((user, item["text"].as_str()?.to_owned()))
                })
                .collect();
        } else {
            self.status = Some("The hub did not return chat history.");
        }
        false
    }

    pub fn disconnect(&mut self) {
        let interrupted = self.waiting();
        *self = Self::default();
        if interrupted {
            self.status = Some("Connection lost. Check Hub chat before sending again.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_chat_requires_capability_and_uses_only_explicit_text() {
        let mut chat = Chat::default();
        assert!(
            chat.request("not-sent".into(), Op::Send, Some("private"))
                .is_none()
        );
        assert_eq!(
            chat.request("cap".into(), Op::Capabilities, None),
            Some(json!({"t":"assistant_chat","op":"capabilities","request_id":"cap"}))
        );
        assert!(!chat.reply(&json!({"t":"assistant_chat_result","request_id":"unrelated","ok":true,"configured":true})));
        assert!(chat.reply(
            &json!({"t":"assistant_chat_result","request_id":"cap","ok":true,"configured":true})
        ));
        assert!(
            chat.request("oversize".into(), Op::Send, Some(&"z".repeat(4001)))
                .is_none()
        );
        assert_eq!(
            chat.request("send".into(), Op::Send, Some("only typed text")),
            Some(
                json!({"t":"assistant_chat","op":"send","request_id":"send","text":"only typed text"})
            )
        );
        assert!(
            chat.request("duplicate".into(), Op::Send, Some("duplicate"))
                .is_none()
        );
        chat.disconnect();
        assert!(!chat.configured && chat.messages.is_empty() && !chat.waiting());
        assert!(!chat.reply(
            &json!({"t":"assistant_chat_result","request_id":"send","ok":true,"messages":[]})
        ));
    }
}
