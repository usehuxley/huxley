//! The emails signers and CC recipients get. They're built in the
//! transaction that decides them and sent after it commits.

use huxley_email::{Email, action_email};
use time::OffsetDateTime;

/// Where the signing page lives: the portal's address for the envelope's
/// organization.
#[derive(Debug, Clone)]
pub struct Links {
    pub base: String,
}

impl Links {
    pub fn sign(&self, token: &str) -> String {
        format!("{}/sign/{token}", self.base.trim_end_matches('/'))
    }
}

fn date(t: OffsetDateTime) -> String {
    format!("{} {}, {}", t.month(), t.day(), t.year())
}

/// Asking someone to sign (or, `reminder`, reminding them).
#[allow(clippy::too_many_arguments)]
pub fn invite(
    to: &str,
    name: &str,
    sender: &str,
    title: &str,
    message: &str,
    link: &str,
    expires: Option<OffsetDateTime>,
    reminder: bool,
) -> Email {
    let subject = if reminder {
        format!("Reminder: please sign {title}")
    } else {
        format!("Please sign {title}")
    };
    let mut body = format!("{sender} sent you “{title}” to review and sign.");
    if !message.trim().is_empty() {
        body.push_str("\n\n");
        body.push_str(message.trim());
    }
    let mut footer =
        "This link is just for you: please don't forward it. You can download the document before you sign, or decline to sign it."
            .to_owned();
    if let Some(e) = expires {
        footer.push_str(" It can be signed until ");
        footer.push_str(&date(e));
        footer.push('.');
    }
    action_email(
        to,
        &subject,
        &format!("Hello {name},"),
        &body,
        "Review and Sign",
        link,
        &footer,
    )
}

/// A copy for a CC recipient or signer once everyone has signed.
pub fn completed(to: &str, name: &str, title: &str, link: &str) -> Email {
    action_email(
        to,
        &format!("Signed by everyone: {title}"),
        &format!("Hello {name},"),
        &format!(
            "Everyone has signed “{title}”. The signed copy, with its certificate of completion, is ready to download for the next 30 days."
        ),
        "Download the Signed Copy",
        link,
        "Keep a copy for your records. Anyone can check it hasn't changed on the Verify page.",
    )
}

/// The envelope stopped (declined, voided or expired) before they signed.
pub fn stopped(to: &str, name: &str, title: &str, why: &str) -> Email {
    let text = format!("Hello {name},\n\n{why}\n\nYou don't need to do anything.\n");
    let html = format!(
        "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328;line-height:1.5\">\
         <p>Hello {},</p><p>{}</p><p>You don't need to do anything.</p></body></html>",
        escape(name),
        escape(why)
    );
    Email {
        to: to.to_owned(),
        subject: format!("No longer needs your signature: {title}"),
        text,
        html,
        reply: None,
        attachments: Vec::new(),
        sender: None,
        list_unsubscribe: None,
        message_id: None,
    }
}

/// A one-time code.
pub fn code(to: &str, name: &str, title: &str, code: &str) -> Email {
    let text = format!(
        "Hello {name},\n\nYour code to open “{title}” is {code}. It works for 10 minutes.\n\nIf you didn't ask for it, someone may have your signing link: don't share the code.\n"
    );
    let html = format!(
        "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328;line-height:1.5\">\
         <p>Hello {},</p><p>Your code to open “{}” is</p>\
         <p style=\"font-size:24px;font-weight:600;letter-spacing:4px\">{code}</p>\
         <p>It works for 10 minutes.</p>\
         <p style=\"color:#57606a;font-size:13px\">If you didn't ask for it, someone may have your signing link: don't share the code.</p>\
         </body></html>",
        escape(name),
        escape(title)
    );
    Email {
        to: to.to_owned(),
        subject: format!("Your code: {code}"),
        text,
        html,
        reply: None,
        attachments: Vec::new(),
        sender: None,
        list_unsubscribe: None,
        message_id: None,
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
