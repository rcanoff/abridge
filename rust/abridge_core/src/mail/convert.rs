//! Conversions between the network, content, and store crates' types. Pure and CPU-bound; run header and body
//! conversion on a blocking thread.

use abridge_mail_content as content;
use abridge_mail_net::imap::{self as net, BodyPart, FlagUpdate, MessageMetadata};
use abridge_mail_store::{
  self as store, AttachmentInput, BodyInput, BodySource, BodyState, Envelope, FlagChange, MailboxInput, NewMessage,
};

use super::extract;

pub(crate) const fn store_role(role: net::MailboxRole) -> store::MailboxRole {
  match role {
    net::MailboxRole::Inbox => store::MailboxRole::Inbox,
    net::MailboxRole::Sent => store::MailboxRole::Sent,
    net::MailboxRole::Drafts => store::MailboxRole::Drafts,
    net::MailboxRole::Trash => store::MailboxRole::Trash,
    net::MailboxRole::Junk => store::MailboxRole::Junk,
    net::MailboxRole::Archive => store::MailboxRole::Archive,
    net::MailboxRole::AllMail => store::MailboxRole::AllMail,
  }
}

pub(crate) const fn net_role(role: store::MailboxRole) -> net::MailboxRole {
  match role {
    store::MailboxRole::Inbox => net::MailboxRole::Inbox,
    store::MailboxRole::Sent => net::MailboxRole::Sent,
    store::MailboxRole::Drafts => net::MailboxRole::Drafts,
    store::MailboxRole::Trash => net::MailboxRole::Trash,
    store::MailboxRole::Junk => net::MailboxRole::Junk,
    store::MailboxRole::Archive => net::MailboxRole::Archive,
    store::MailboxRole::AllMail => net::MailboxRole::AllMail,
  }
}

/// Gmail's virtual views by path, for a `LIST` that left their `\Flagged`/`\Important` attributes out.
const GMAIL_VIEWS: [&str; 4] = [
  "[Gmail]/Starred",
  "[Gmail]/Important",
  "[Google Mail]/Starred",
  "[Google Mail]/Important",
];

/// Whether a listed mailbox is cached and shown: not a `\Noselect`/`\NonExistent` container (Gmail's bare
/// `[Gmail]`), and not one of Gmail's virtual views `\Important` and `\Flagged` (Starred), whose state already comes
/// from each message's flags. On Gmail (`gmail`: `X-GM-EXT-1`) a view whose attributes are missing is recognized by
/// its path.
pub(crate) fn is_listed(mailbox: &net::Mailbox, gmail: bool) -> bool {
  let has = |name: &str| {
    mailbox
      .attributes
      .iter()
      .any(|attribute| attribute.eq_ignore_ascii_case(name))
  };
  let view = has("\\Important")
    || has("\\Flagged")
    || (gmail && GMAIL_VIEWS.iter().any(|path| path.eq_ignore_ascii_case(&mailbox.name)));
  mailbox.selectable && !view
}

pub(crate) fn mailbox_input(mailbox: &net::Mailbox) -> MailboxInput {
  MailboxInput {
    path: mailbox.name.clone(),
    delimiter: mailbox.delimiter.clone(),
    role: mailbox.role.map(store_role),
    attributes: mailbox.attributes.clone(),
  }
}

pub(crate) const fn store_flags(flags: &net::Flags) -> store::Flags {
  store::Flags {
    seen: flags.seen,
    flagged: flags.flagged,
    answered: flags.answered,
    draft: flags.draft,
    deleted: flags.deleted,
  }
}

pub(crate) const fn flag_change(update: &FlagUpdate) -> FlagChange {
  FlagChange {
    uid: update.uid,
    modseq: update.modseq,
    flags: store_flags(&update.flags),
  }
}

/// Maps a `BODYSTRUCTURE` tree to the content crate's part tree, decoding file names. Nested messages stay leaves:
/// they are attachments, not body.
pub(crate) fn part_node(part: &BodyPart) -> content::PartNode {
  let is_message = part.mime_type.starts_with("message/");
  content::PartNode {
    part_path: part.part_path.clone(),
    mime_type: part.mime_type.clone(),
    charset: part.param("charset").map(str::to_owned),
    flowed: part.param("format").is_some_and(|v| v.eq_ignore_ascii_case("flowed")),
    delsp: part.param("delsp").is_some_and(|v| v.eq_ignore_ascii_case("yes")),
    transfer_encoding: Some(part.transfer_encoding.clone()).filter(|te| !te.is_empty()),
    disposition: part.disposition.clone(),
    filename: content::decode_part_filename(&part.params, &part.disposition_params),
    content_id: part.content_id.as_deref().map(strip_angles).filter(|id| !id.is_empty()),
    start: part.param("start").map(strip_angles),
    size: decoded_size_estimate(u64::from(part.size), &part.transfer_encoding, part.lines),
    children: if is_message {
      Vec::new()
    } else {
      part.children.iter().map(part_node).collect()
    },
  }
}

/// The decoded size of a part from its `BODYSTRUCTURE` (encoded) size: base64 carries 3 bytes per 4 characters.
/// When the server reports the part's line count (text and message parts), exactly one CRLF per line is removed;
/// otherwise lines are assumed to be 76 characters plus CRLF, the RFC 2045 maximum, so shorter lines (64 or 72
/// characters, as some senders use) overestimate by up to about 2%. Quoted-printable and the identity encodings are
/// counted as they are. The exact size replaces this once the bytes are fetched.
pub(crate) fn decoded_size_estimate(encoded: u64, transfer_encoding: &str, lines: Option<u32>) -> u64 {
  if !transfer_encoding.trim().eq_ignore_ascii_case("base64") {
    return encoded;
  }
  let lines = lines.map_or_else(|| encoded.div_ceil(78), u64::from);
  let characters = encoded.saturating_sub(lines.saturating_mul(2));
  characters / 4 * 3
}

fn strip_angles(value: &str) -> String {
  value.trim().trim_start_matches('<').trim_end_matches('>').to_owned()
}

fn store_address(address: &content::Address) -> store::Address {
  store::Address {
    name: address.name.clone(),
    address: address.address.clone(),
  }
}

fn addresses(list: &[content::Address]) -> Vec<store::Address> {
  list.iter().map(store_address).collect()
}

pub(crate) fn envelope(headers: &content::Headers, internal_date: Option<i64>, has_attachments: bool) -> Envelope {
  Envelope {
    message_id: headers.message_id.clone(),
    in_reply_to: headers.in_reply_to.first().cloned(),
    references: headers.references.clone(),
    subject: headers.subject.clone().unwrap_or_default(),
    date: headers.date.or(internal_date).unwrap_or(0),
    from: addresses(&headers.from),
    to: addresses(&headers.to),
    cc: addresses(&headers.cc),
    bcc: addresses(&headers.bcc),
    reply_to: addresses(&headers.reply_to),
    list_id: headers.list.id.clone(),
    list_unsubscribe: Some(headers.list.unsubscribe.join(", ")).filter(|v| !v.is_empty()),
    has_attachments,
  }
}

/// A store row for a fetched message's metadata.
pub(crate) fn new_message(meta: &MessageMetadata, limits: &content::Limits) -> NewMessage {
  let has_attachments = meta.structure.as_ref().is_some_and(|structure| {
    content::plan_parts(&part_node(structure), limits)
      .attachments
      .iter()
      .any(|attachment| !attachment.inline)
  });
  let envelope = match content::parse_headers(&meta.header_bytes, limits) {
    Ok((headers, _)) => envelope(&headers, meta.internal_date, has_attachments),
    Err(_) => Envelope {
      date: meta.internal_date.unwrap_or(0),
      has_attachments,
      ..Envelope::default()
    },
  };
  NewMessage {
    uid: meta.uid,
    modseq: meta.modseq,
    flags: store_flags(&meta.flags),
    internal_date: meta.internal_date,
    size: Some(u64::from(meta.size)),
    envelope,
    gm_msgid: meta.gm_msgid,
    gm_thrid: meta.gm_thrid,
  }
}

const fn body_source(source: content::BodySource) -> BodySource {
  match source {
    content::BodySource::Html => BodySource::Html,
    content::BodySource::Plain | content::BodySource::Calendar | content::BodySource::Empty => BodySource::Plain,
  }
}

fn non_empty(text: String) -> Option<String> {
  (!text.trim().is_empty()).then_some(text)
}

/// A whole parsed message: body plus every attachment with its bytes, and document text for search.
pub(crate) fn full_body(parsed: content::ParsedMessage) -> BodyInput {
  let attachments = parsed
    .attachments
    .into_iter()
    .map(|attachment| {
      let extracted_text = if attachment.inline {
        None
      } else {
        extract::attachment_text(&attachment.bytes, &attachment.mime_type, &attachment.filename)
      };
      AttachmentInput {
        part_path: attachment.part_path,
        filename: Some(attachment.filename),
        mime_type: attachment.mime_type,
        size: Some(attachment.size),
        content_id: attachment.content_id,
        inline: attachment.inline,
        bytes: Some(attachment.bytes),
        extracted_text,
      }
    })
    .collect();
  BodyInput {
    state: BodyState::Full,
    markdown: parsed.body.markdown,
    quoted_markdown: parsed.body.quoted_markdown,
    signature: parsed.body.signature,
    source: body_source(parsed.body.source),
    snippet: non_empty(parsed.snippet),
    attachments,
  }
}

/// A body built from text parts; attachments are listed without bytes and fetched on demand.
pub(crate) fn text_body(outcome: content::BodyOutcome, plan: &content::PartPlan) -> BodyInput {
  BodyInput {
    state: BodyState::Text,
    markdown: outcome.body.markdown,
    quoted_markdown: outcome.body.quoted_markdown,
    signature: outcome.body.signature,
    source: body_source(outcome.body.source),
    snippet: non_empty(outcome.snippet),
    attachments: plan
      .attachments
      .iter()
      .map(|attachment| AttachmentInput {
        part_path: attachment.part_path.clone(),
        filename: Some(attachment.filename.clone()),
        mime_type: attachment.mime_type.clone(),
        size: Some(attachment.size),
        content_id: attachment.content_id.clone(),
        inline: attachment.inline,
        bytes: None,
        extracted_text: None,
      })
      .collect(),
  }
}

/// The attachments a message's `BODYSTRUCTURE` lists, without bytes, for [`abridge_mail_store::Store::plan_attachments`].
pub(crate) fn planned_attachments(structure: &BodyPart, limits: &content::Limits) -> Vec<AttachmentInput> {
  content::plan_parts(&part_node(structure), limits)
    .attachments
    .iter()
    .map(|attachment| AttachmentInput {
      part_path: attachment.part_path.clone(),
      filename: Some(attachment.filename.clone()),
      mime_type: attachment.mime_type.clone(),
      size: Some(attachment.size),
      content_id: attachment.content_id.clone(),
      inline: attachment.inline,
      bytes: None,
      extracted_text: None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::decoded_size_estimate;

  #[test]
  fn estimates_base64_parts_at_their_decoded_size() {
    // 888_748 bytes encode to 1_216_184 characters at 76 per line plus CRLF.
    let estimate = decoded_size_estimate(1_216_184, "BASE64", None);
    assert!(estimate.abs_diff(888_748) < 64, "{estimate}");
    // 101_987 bytes at 72 characters per line: 1_889 lines, 139_762 encoded bytes. The line count makes it exact
    // up to padding.
    let estimate = decoded_size_estimate(139_762, "base64", Some(1_889));
    assert!(estimate.abs_diff(101_987) <= 2, "{estimate}");
    assert_eq!(decoded_size_estimate(326, "7bit", None), 326);
    assert_eq!(decoded_size_estimate(0, "base64", None), 0);
  }
}
