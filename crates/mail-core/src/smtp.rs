use crate::model::{Account, Outgoing};
use anyhow::{anyhow, Context, Result};
use lettre::message::header::ContentType;
use base64::Engine as _;
use lettre::address::Envelope;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::path::Path;
use std::time::Duration;

fn transport(acc: &Account, password: &str) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let builder = if acc.smtp_port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&acc.smtp_host)?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&acc.smtp_host)?
    };
    Ok(builder
        .port(acc.smtp_port)
        .credentials(Credentials::new(acc.email.clone(), password.to_string()))
        .timeout(Some(Duration::from_secs(30)))
        .build())
}

pub async fn test(acc: &Account, password: &str) -> Result<()> {
    let ok = transport(acc, password)?.test_connection().await.context("Outgoing server")?;
    if ok {
        Ok(())
    } else {
        Err(anyhow!("Outgoing server refused the connection"))
    }
}

fn mailbox(s: &str) -> Result<Mailbox> {
    let trimmed = s.trim();
    if let Ok(mb) = trimmed.parse::<Mailbox>() {
        return Ok(mb);
    }
    if let Some((raw_name, rest)) = trimmed.rsplit_once('<') {
        if let Some(addr_str) = rest.strip_suffix('>') {
            if let Ok(addr) = addr_str.trim().parse::<Address>() {
                let name = raw_name.trim();
                let name = name
                    .strip_prefix('"')
                    .and_then(|n| n.strip_suffix('"'))
                    .unwrap_or(name)
                    .trim();
                let display = if name.is_empty() || name.eq_ignore_ascii_case(addr_str.trim()) {
                    None
                } else {
                    Some(name.to_string())
                };
                return Ok(Mailbox::new(display, addr));
            }
        }
    }
    Err(anyhow!("Invalid address: {s}"))
}

pub struct InlineImage {
    pub cid: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Replaces `src="data:image/...;base64,..."` with `cid:` references so mail apps
/// show the images inline. Returns the rewritten HTML and the extracted images.
#[cfg(test)]
pub fn extract_inline_images(html: &str, domain: &str) -> (String, Vec<InlineImage>) {
    extract_inline_images_with_resolver(html, domain, |_, _| None)
}

/// Replaces both `data:image/...;base64,...` and local `mailvern-cid://localhost/{msg_id}/{part_idx}`
/// references with outgoing MIME `cid:` parts.
pub fn extract_inline_images_with_resolver<F>(html: &str, domain: &str, resolve_cid: F) -> (String, Vec<InlineImage>)
where
    F: Fn(i64, usize) -> Option<(String, Vec<u8>)>,
{
    let cid_prefix = crate::parse::CID_URI_PREFIX;
    let mut out = String::with_capacity(html.len());
    let mut images = Vec::new();
    let mut resolved_cache: std::collections::HashMap<(i64, usize), String> = std::collections::HashMap::new();
    let mut rest = html;
    loop {
        let next_data = rest.find("data:image/");
        let next_cid = rest.find(cid_prefix);
        let (pos, is_cid) = match (next_data, next_cid) {
            (Some(a), Some(b)) => if a <= b { (a, false) } else { (b, true) },
            (Some(a), None) => (a, false),
            (None, Some(b)) => (b, true),
            (None, None) => break,
        };
        let (before, tail) = rest.split_at(pos);
        let quote = before.chars().last();
        let end = match quote {
            Some(q @ ('"' | '\'')) => tail.find(q),
            _ => tail.find(|c: char| c.is_whitespace() || c == '>' || c == ')'),
        };
        let Some(end) = end else {
            let skip = if is_cid { cid_prefix.len() } else { "data:image/".len() };
            out.push_str(before);
            out.push_str(&tail[..skip]);
            rest = &tail[skip..];
            continue;
        };
        let uri = &tail[..end];
        out.push_str(before);
        if is_cid {
            let parsed = uri.strip_prefix(cid_prefix).and_then(|s| {
                let (m, p) = s.split_once('/')?;
                Some((m.parse::<i64>().ok()?, p.parse::<usize>().ok()?))
            });
            match parsed {
                Some(key) => {
                    if let Some(existing) = resolved_cache.get(&key) {
                        out.push_str("cid:");
                        out.push_str(existing);
                    } else if let Some((mime, bytes)) = resolve_cid(key.0, key.1) {
                        let cid = format!("{}@{}", uuid::Uuid::new_v4(), domain);
                        out.push_str("cid:");
                        out.push_str(&cid);
                        resolved_cache.insert(key, cid.clone());
                        images.push(InlineImage { cid, mime, bytes });
                    } else {
                        out.push_str(uri);
                    }
                }
                None => out.push_str(uri),
            }
        } else {
            let decoded = uri.split_once(";base64,").and_then(|(head, data)| {
                let mime = head.trim_start_matches("data:").to_string();
                let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
                base64::engine::general_purpose::STANDARD.decode(clean).ok().map(|b| (mime, b))
            });
            match decoded {
                Some((mime, bytes)) => {
                    let cid = format!("{}@{}", uuid::Uuid::new_v4(), domain);
                    out.push_str("cid:");
                    out.push_str(&cid);
                    images.push(InlineImage { cid, mime, bytes });
                }
                None => out.push_str(uri),
            }
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    (out, images)
}

/// A fresh Message-ID on the account's domain.
pub fn new_message_id(acc: &Account) -> String {
    let domain = acc.email.split('@').nth(1).unwrap_or("mailvern.local");
    format!("<{}@{}>", uuid::Uuid::new_v4(), domain)
}

/// Who the SMTP server is told the message is from and for (Bcc included).
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SimpleEnvelope {
    pub from: String,
    pub to: Vec<String>,
}

/// A message ready to queue: its bytes and envelope.
pub struct Built {
    pub raw: Vec<u8>,
    pub envelope: SimpleEnvelope,
}

/// The `Auto-Submitted` header (RFC 3834), on mail rules send.
#[derive(Clone)]
struct AutoSubmitted(String);

impl lettre::message::header::Header for AutoSubmitted {
    fn name() -> lettre::message::header::HeaderName {
        lettre::message::header::HeaderName::new_from_ascii_str("Auto-Submitted")
    }

    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(AutoSubmitted(s.to_string()))
    }

    fn display(&self) -> lettre::message::header::HeaderValue {
        lettre::message::header::HeaderValue::new(Self::name(), self.0.clone())
    }
}

/// Builds the MIME message. Attachments are read now, so a queued message doesn't
/// depend on files that may be gone by the time it is sent.
///
/// A draft keeps its Bcc header (so reopening it shows Bcc) and may have no recipients yet.
#[cfg(test)]
pub fn build(acc: &Account, out: &Outgoing, message_id: &str, draft: bool) -> Result<Built> {
    build_with_resolver(acc, out, message_id, draft, |_, _| None)
}

/// Like `build`, but also resolves local `mailvern-cid://localhost/{msg_id}/{part_idx}` inline
/// images (e.g. from quoted replies, forwards, or reopened drafts) directly into MIME `cid:` parts.
pub fn build_with_resolver<F>(acc: &Account, out: &Outgoing, message_id: &str, draft: bool, resolve_cid: F) -> Result<Built>
where
    F: Fn(i64, usize) -> Option<(String, Vec<u8>)>,
{
    let sender_email = out
        .from_email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&acc.email);
    let alias_name = acc
        .aliases
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(sender_email))
        .map(|a| a.name.trim())
        .filter(|s| !s.is_empty());
    let sender_name = out
        .from_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(alias_name)
        .or_else(|| {
            let n = acc.name.trim();
            (!n.is_empty()).then_some(n)
        })
        .map(str::to_string);
    let domain = sender_email.split('@').nth(1).unwrap_or("mailvern.local");
    let from_addr: Address = sender_email.parse().map_err(|_| anyhow!("Invalid From address: {sender_email}"))?;
    let from = Mailbox::new(sender_name, from_addr.clone());
    let mut b = Message::builder().from(from).subject(&out.subject).message_id(Some(message_id.to_string()));
    let reply_to = match out.reply_to.as_deref() {
        Some(rt) => rt.trim(),
        None => acc.reply_to.trim(),
    };
    if !reply_to.is_empty() {
        b = b.reply_to(mailbox(reply_to)?);
    }
    if draft {
        // Lettre needs an envelope to build; a draft is never sent, so any will do.
        b = b.keep_bcc().envelope(Envelope::new(Some(from_addr.clone()), vec![from_addr])?);
    }
    for t in &out.to {
        b = b.to(mailbox(t)?);
    }
    for t in &out.cc {
        b = b.cc(mailbox(t)?);
    }
    for t in &out.bcc {
        b = b.bcc(mailbox(t)?);
    }
    if let Some(irt) = out.in_reply_to.as_ref().filter(|s| !s.is_empty()) {
        b = b.in_reply_to(irt.clone());
    }
    if let Some(r) = out.references.as_ref().filter(|s| !s.is_empty()) {
        b = b.references(r.clone());
    }
    if let Some(v) = out.auto_submitted.as_ref().filter(|s| !s.is_empty()) {
        b = b.header(AutoSubmitted(v.clone()));
    }

    let (html, images) = extract_inline_images_with_resolver(&out.html, domain, resolve_cid);
    let body = if images.is_empty() {
        MultiPart::alternative_plain_html(out.text.clone(), html)
    } else {
        let mut related = MultiPart::related().singlepart(SinglePart::html(html));
        for img in images {
            let ct = ContentType::parse(&img.mime).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
            related = related.singlepart(Attachment::new_inline(img.cid).body(img.bytes, ct));
        }
        MultiPart::alternative().singlepart(SinglePart::plain(out.text.clone())).multipart(related)
    };
    let msg = if out.attachments.is_empty() {
        b.multipart(body)?
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for path in &out.attachments {
            let p = Path::new(path);
            let bytes = std::fs::read(p).with_context(|| format!("Can't read {path}"))?;
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
            let mime = mime_guess::from_path(p).first_or_octet_stream().to_string();
            let ct = ContentType::parse(&mime).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
            mixed = mixed.singlepart(Attachment::new(name).body(bytes, ct));
        }
        b.multipart(mixed)?
    };

    let env = msg.envelope();
    let envelope = SimpleEnvelope {
        from: env.from().map(|a| a.to_string()).unwrap_or_default(),
        to: env.to().iter().map(|a| a.to_string()).collect(),
    };
    Ok(Built { raw: msg.formatted(), envelope })
}

/// Builds an iMIP (RFC 6047) RSVP reply email carrying `text/plain` and `text/calendar; method=REPLY`.
pub fn build_rsvp(
    acc: &Account,
    to_email: &str,
    subject: &str,
    plain: &str,
    ics_body: &str,
    message_id: &str,
    in_reply_to: Option<&str>,
    references: Option<&str>,
) -> Result<Built> {
    let from_addr: Address = acc.email.parse()?;
    let from = Mailbox::new(Some(acc.name.clone()).filter(|n| !n.is_empty()), from_addr);
    let mut b = Message::builder()
        .from(from)
        .to(mailbox(to_email)?)
        .subject(subject)
        .message_id(Some(message_id.to_string()));
    if let Some(irt) = in_reply_to.filter(|s| !s.is_empty()) {
        b = b.in_reply_to(irt.to_string());
    }
    if let Some(r) = references.filter(|s| !s.is_empty()) {
        b = b.references(r.to_string());
    }
    let cal_ct = ContentType::parse("text/calendar; charset=utf-8; method=REPLY")
        .unwrap_or_else(|_| ContentType::parse("text/calendar").unwrap());
    let cal_part = SinglePart::builder().header(cal_ct).body(ics_body.to_string());
    let alt = MultiPart::alternative().singlepart(SinglePart::plain(plain.to_string())).singlepart(cal_part);
    let msg = b.multipart(alt)?;
    let env = msg.envelope();
    let envelope = SimpleEnvelope {
        from: env.from().map(|a| a.to_string()).unwrap_or_default(),
        to: env.to().iter().map(|a| a.to_string()).collect(),
    };
    Ok(Built { raw: msg.formatted(), envelope })
}

/// Sends already-built bytes.
pub async fn send_raw(acc: &Account, password: &str, envelope: &SimpleEnvelope, raw: &[u8]) -> Result<()> {
    let from: Address = envelope.from.parse()?;
    let to = envelope.to.iter().map(|a| a.parse::<Address>()).collect::<Result<Vec<_>, _>>()?;
    let env = Envelope::new(Some(from), to)?;
    transport(acc, password)?.send_raw(&env, raw).await.context("Couldn't send")?;
    Ok(())
}

/// Replaces the Date header, so a message queued earlier carries the time it is actually sent.
pub fn redate(raw: &[u8], date: chrono::DateTime<chrono::Local>) -> Vec<u8> {
    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 2).unwrap_or(raw.len());
    let new_line = format!("Date: {}\r\n", date.to_rfc2822());
    let mut pos = 0;
    while pos < header_end {
        let line_end = raw[pos..header_end].windows(2).position(|w| w == b"\r\n").map(|p| pos + p + 2).unwrap_or(header_end);
        if raw[pos..line_end].len() >= 5 && raw[pos..pos + 5].eq_ignore_ascii_case(b"date:") {
            // Include folded continuation lines.
            let mut end = line_end;
            while end < header_end && matches!(raw[end], b' ' | b'\t') {
                end = raw[end..header_end].windows(2).position(|w| w == b"\r\n").map(|p| end + p + 2).unwrap_or(header_end);
            }
            let mut out = Vec::with_capacity(raw.len() + 8);
            out.extend_from_slice(&raw[..pos]);
            out.extend_from_slice(new_line.as_bytes());
            out.extend_from_slice(&raw[end..]);
            return out;
        }
        pos = line_end;
    }
    let mut out = new_line.into_bytes();
    out.extend_from_slice(raw);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_images_become_cid_parts() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNGfake");
        let html = format!(r#"<p>Hi</p><img src="data:image/png;base64,{png}" style="max-width:100%"><img src='https://x.com/a.png'>"#);
        let (out, imgs) = extract_inline_images(&html, "example.com");
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].mime, "image/png");
        assert_eq!(imgs[0].bytes, b"\x89PNGfake");
        assert!(out.contains(&format!("src=\"cid:{}\"", imgs[0].cid)));
        assert!(out.contains("https://x.com/a.png"));
        assert!(!out.contains("data:image"));
    }

    fn acc() -> Account {
        Account {
            id: 1,
            name: "Me".into(),
            email: "me@example.com".into(),
            imap_host: String::new(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 465,
            color: String::new(),
            signature: String::new(),
            position: 0,
            label: String::new(),
            ..Default::default()
        }
    }

    fn out(to: &[&str], bcc: &[&str]) -> Outgoing {
        Outgoing {
            account_id: 1,
            to: to.iter().map(|s| s.to_string()).collect(),
            cc: vec![],
            bcc: bcc.iter().map(|s| s.to_string()).collect(),
            subject: "Hi".into(),
            html: "<p>Hi</p>".into(),
            text: "Hi".into(),
            attachments: vec![],
            in_reply_to: None,
            references: None,
            message_id: None,
            auto_submitted: None,
            ..Default::default()
        }
    }

    #[test]
    fn build_respects_alias_and_reply_to() {
        let mut a = acc();
        a.aliases.push(crate::model::Alias { name: "Support".into(), email: "support@example.com".into() });
        a.reply_to = "replies@example.com".into();
        let mut o = out(&["bob@example.org"], &[]);
        o.from_email = Some("support@example.com".into());
        let built = build(&a, &o, "<id1@example.com>", false).unwrap();
        let raw = String::from_utf8_lossy(&built.raw);
        assert!(raw.contains("From: Support <support@example.com>"), "{raw}");
        assert!(raw.contains("Reply-To: replies@example.com"), "{raw}");
        assert_eq!(built.envelope.from, "support@example.com");

        // Explicit per-message Reply-To overrides default; empty clears it.
        o.reply_to = Some("custom@example.com".into());
        let raw2 = String::from_utf8_lossy(&build(&a, &o, "<id2@example.com>", false).unwrap().raw).to_string();
        assert!(raw2.contains("Reply-To: custom@example.com"), "{raw2}");
        o.reply_to = Some(String::new());
        let raw3 = String::from_utf8_lossy(&build(&a, &o, "<id3@example.com>", false).unwrap().raw).to_string();
        assert!(!raw3.contains("Reply-To:"), "{raw3}");
    }

    #[test]
    fn rule_mail_says_it_was_sent_automatically() {
        let mut o = out(&["a@x.com"], &[]);
        assert!(!String::from_utf8_lossy(&build(&acc(), &o, "<4@example.com>", false).unwrap().raw).contains("Auto-Submitted"));
        o.auto_submitted = Some("auto-replied".into());
        let raw = String::from_utf8_lossy(&build(&acc(), &o, "<5@example.com>", false).unwrap().raw).to_string();
        assert!(raw.contains("Auto-Submitted: auto-replied\r\n"));
    }

    #[test]
    fn sent_mail_hides_bcc_but_envelope_has_it() {
        let b = build(&acc(), &out(&["a@x.com"], &["secret@x.com"]), "<1@example.com>", false).unwrap();
        let raw = String::from_utf8_lossy(&b.raw);
        assert!(!raw.contains("secret@x.com"));
        assert!(raw.contains("Message-ID: <1@example.com>"));
        assert_eq!(b.envelope.to, vec!["a@x.com", "secret@x.com"]);
        assert_eq!(b.envelope.from, "me@example.com");
    }

    #[test]
    fn drafts_keep_bcc_and_need_no_recipients() {
        let b = build(&acc(), &out(&[], &["secret@x.com"]), "<2@example.com>", true).unwrap();
        assert!(String::from_utf8_lossy(&b.raw).contains("Bcc: secret@x.com"));
        build(&acc(), &out(&[], &[]), "<3@example.com>", true).unwrap();
    }

    #[test]
    fn redate_replaces_the_date_header_only() {
        let raw = b"From: a@x.com\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\nSubject: Date: not this\r\n\r\nDate: body".to_vec();
        let when = chrono::Local::now();
        let out = String::from_utf8(redate(&raw, when)).unwrap();
        assert!(out.contains(&format!("Date: {}\r\n", when.to_rfc2822())));
        assert!(!out.contains("2024"));
        assert!(out.contains("Subject: Date: not this"));
        assert!(out.ends_with("\r\n\r\nDate: body"));
    }

    #[test]
    fn html_without_images_is_unchanged() {
        let (out, imgs) = extract_inline_images("<b>plain</b> text about data:image/ in prose", "e.com");
        assert!(imgs.is_empty());
        assert_eq!(out, "<b>plain</b> text about data:image/ in prose");
    }

    #[test]
    fn unclosed_quote_does_not_skip_later_inline_images() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNGok");
        let html = format!(r#"<p>note 'data:image/ broken</p><img src="data:image/png;base64,{png}">"#);
        let (out, imgs) = extract_inline_images(&html, "example.com");
        assert_eq!(imgs.len(), 1);
        assert!(out.contains(&format!("src=\"cid:{}\"", imgs[0].cid)));
    }

    #[test]
    fn mailvern_cid_urls_resolve_into_inline_mime_parts() {
        let html = r#"<img src="mailvern-cid://localhost/42/1"><img src="mailvern-cid://localhost/42/1">"#;
        let (out, imgs) = extract_inline_images_with_resolver(html, "example.com", |mid, pidx| {
            assert_eq!((mid, pidx), (42, 1));
            Some(("image/png".into(), vec![1, 2, 3, 4]))
        });
        // Repeated references to the same local inline image share one outgoing cid part.
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].mime, "image/png");
        assert_eq!(imgs[0].bytes, vec![1, 2, 3, 4]);
        let expected = format!("src=\"cid:{}\"", imgs[0].cid);
        assert_eq!(out.matches(&expected).count(), 2);
    }

    #[test]
    fn mailbox_handles_unquoted_special_display_names() {
        // Email used as its own unquoted display name should collapse to a bare address.
        let mb = mailbox("nur.lukman@linknet.co.id <nur.lukman@linknet.co.id>").unwrap();
        assert_eq!(mb.name, None);
        assert_eq!(mb.email.to_string(), "nur.lukman@linknet.co.id");

        // Unquoted display name with dots/commas should be preserved and accepted by build().
        let mb = mailbox("Dr. Jane Smith <jane@example.com>").unwrap();
        assert_eq!(mb.name.as_deref(), Some("Dr. Jane Smith"));
        assert_eq!(mb.email.to_string(), "jane@example.com");

        let built = build(
            &acc(),
            &out(&["nur.lukman@linknet.co.id <nur.lukman@linknet.co.id>", "Dr. Jane Smith <jane@example.com>"], &[]),
            "<6@example.com>",
            false,
        )
        .unwrap();
        assert_eq!(built.envelope.to, vec!["nur.lukman@linknet.co.id", "jane@example.com"]);

        // Invalid addresses and trailing garbage must still be rejected.
        assert!(mailbox("not-an-email").is_err());
        assert!(mailbox("Name <not-an-email>").is_err());
        assert!(mailbox("Name <a@b.com> extra").is_err());
    }
}
