use std::time::Duration;

use gpui::{prelude::*, *};
use serde::Serialize;
use windows::Win32::System::Com::CoCreateGuid;

use crate::update::{CURRENT_VERSION, agent};

use super::{
    MUTED_TEXT, action, chip,
    motion::PressFeedback,
    section_title,
    text_input::{TextChanged, TextInput},
};

const MAX_MESSAGE: usize = 4_000;
const DEFAULT_ENDPOINT: &str = "https://hexnotch-feedback.siabulhassan.workers.dev/feedback";

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    BugReport,
    FeatureRequest,
    #[default]
    Question,
}

impl Kind {
    const CHOICES: [(Self, &'static str); 3] = [
        (Self::Question, "Question"),
        (Self::BugReport, "Bug report"),
        (Self::FeatureRequest, "Feature request"),
    ];
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Report {
    kind: Kind,
    message: String,
    reply_email: Option<String>,
    version: &'static str,
}

impl Report {
    fn validate(&self) -> Result<(), &'static str> {
        if self.message.is_empty() || self.message.chars().count() > MAX_MESSAGE {
            return Err("Enter a message of up to 4,000 characters.");
        }
        if let Some(email) = &self.reply_email {
            let mut parts = email.split('@');
            let local = parts.next().unwrap_or_default();
            let domain = parts.next().unwrap_or_default();
            if email.len() > 254
                || email.chars().any(|c| c.is_whitespace() || c.is_control())
                || local.is_empty()
                || !domain.contains('.')
                || parts.next().is_some()
            {
                return Err("Enter a valid reply email or leave it blank.");
            }
        }
        Ok(())
    }

    fn send(&self, endpoint: &str, id: &str) -> Result<(), &'static str> {
        let body = serde_json::to_vec(self).map_err(|_| "Couldn’t prepare the feedback.")?;
        match agent(Duration::from_secs(20), 0)
            .post(endpoint)
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", id)
            .send(body.as_slice())
        {
            Ok(response) if response.status() == 202 => Ok(()),
            Err(ureq::Error::StatusCode(422)) => {
                Err("Check your message and reply email, then try again.")
            }
            Err(ureq::Error::StatusCode(429)) => {
                Err("Too many submissions. Wait a minute and try again.")
            }
            _ => Err("Couldn’t send feedback. You can try again."),
        }
    }
}

pub(super) struct FeedbackForm {
    message: Entity<TextInput>,
    reply_email: Entity<TextInput>,
    kind: Kind,
    sending: bool,
    status: Option<Result<(), &'static str>>,
    previous_attempt: Option<(Report, String)>,
}

impl FeedbackForm {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextInput::new("feedback-message", "How can we help?", cx)
                .wrapped()
                .tab_stop()
        });
        let reply_email =
            cx.new(|cx| TextInput::new("feedback-email", "you@example.com", cx).tab_stop());
        for input in [&message, &reply_email] {
            cx.subscribe(input, |_, _, _: &TextChanged, cx| cx.notify())
                .detach();
        }
        Self {
            message,
            reply_email,
            kind: Kind::default(),
            sending: false,
            status: None,
            previous_attempt: None,
        }
    }

    fn report(&self, cx: &App) -> Report {
        let email = self.reply_email.read(cx).value().trim();
        Report {
            kind: self.kind,
            message: self.message.read(cx).value().trim().to_owned(),
            reply_email: (!email.is_empty()).then(|| email.to_owned()),
            version: CURRENT_VERSION,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let report = self.report(cx);
        if let Err(error) = report.validate() {
            self.status = Some(Err(error));
            cx.notify();
            return;
        }
        // When delivery is uncertain, retrying an identical draft uses the same key.
        let id = if let Some((previous, id)) = &self.previous_attempt
            && previous == &report
        {
            id.clone()
        } else if let Ok(id) = unsafe { CoCreateGuid() } {
            format!("{:032x}", id.to_u128())
        } else {
            self.status = Some(Err("Couldn’t prepare the feedback. Try again."));
            cx.notify();
            return;
        };
        self.previous_attempt = Some((report.clone(), id.clone()));
        self.sending = true;
        self.status = None;
        cx.notify();
        let endpoint = option_env!("HEXNOTCH_FEEDBACK_URL")
            .filter(|url| url.starts_with("https://"))
            .unwrap_or(DEFAULT_ENDPOINT);
        cx.spawn(async move |this, cx| {
            let (report, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = report.send(endpoint, &id);
                    (report, result)
                })
                .await;
            let _ = this.update(cx, |form, cx| {
                form.sending = false;
                if result.is_ok() {
                    form.previous_attempt = None;
                    if form.report(cx) == report {
                        form.message.update(cx, TextInput::clear);
                        form.reply_email.update(cx, TextInput::clear);
                    }
                }
                form.status = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for FeedbackForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = !self.sending && !self.message.read(cx).value().trim().is_empty();
        let status = match self.status {
            Some(Ok(())) => Some(("Feedback submitted. Thank you!", 0x69efca)),
            Some(Err(message)) => Some((message, 0xffa59c)),
            None => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .rounded_xl()
            .bg(rgb(super::SURFACE))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(Kind::CHOICES.map(|(kind, label)| {
                        chip(label, self.kind == kind).on_press(cx.listener(
                            move |form, _, _, cx| {
                                form.kind = kind;
                                form.status = None;
                                cx.notify();
                            },
                        ))
                    })),
            )
            .child(self.message.clone())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(section_title("Reply email (optional)"))
                    .child(self.reply_email.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED_TEXT))
                            .child("Sends your message, reply email, and HexNotch version."),
                    )
                    .child(
                        action(if self.sending { "Sending…" } else { "Send" }, ready)
                            .on_press_if(ready, cx.listener(|form, _, _, cx| form.submit(cx))),
                    ),
            )
            .when_some(status, |card, (message, color)| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(message),
                )
            })
    }
}
