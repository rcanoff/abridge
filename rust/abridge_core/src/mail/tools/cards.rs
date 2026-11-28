//! What list cards and search hits carry beyond their summary: up to 5 attachment cards, a longer `snippet` of the
//! newest message's new text, and with `include_body` a compact rendering of that text (`compact`) under one
//! response-wide budget. A card whose text cannot be shown says so (`body_unavailable` with a reason) and the
//! response points at `mail_get_message`.

mod compact;

use abridge_mail_content as content;
use abridge_mail_store::{AttachmentInfo, BodyState, MessageDetail};
use serde_json::{Map, Value, json};

use super::attachment_shape;
use super::ident::{self, IdKind};
use super::shape::{self, put};

/// Attachment cards one card or hit lists before `attachments_more`.
pub(crate) const CARD_ATTACHMENTS: usize = 5;
/// Characters of new text a `snippet` keeps.
pub(crate) const SNIPPET_CHARS: usize = 300;
/// Characters of new text one card's `body` keeps, cut at a paragraph or line boundary.
pub(crate) const CARD_BODY_CHARS: usize = 1_200;
/// Body characters one list or search response carries in all, so a page with bodies stays near 16 KB of JSON.
pub(crate) const PAGE_BODY_CHARS: usize = 8_000;

/// Adds `attachments` (non-inline, at most 5) and `attachments_more` to a card. Every card reads them from the
/// message rows after the page's bodies were fetched, so `file_size` is the same in lists, threads, and search.
pub(crate) fn put_attachments<'a>(
  object: &mut Map<String, Value>,
  account: &str,
  files: impl Iterator<Item = &'a AttachmentInfo>,
) {
  let files: Vec<&AttachmentInfo> = files.filter(|file| !file.inline).collect();
  let cards: Vec<Value> = files
    .iter()
    .take(CARD_ATTACHMENTS)
    .map(|file| {
      let mut card = Map::new();
      put(
        &mut card,
        "attachment_identifier",
        json!(ident::format(IdKind::Attachment, account, file.id)),
      );
      put(&mut card, "file_name", json!(file.filename));
      put(
        &mut card,
        "kind",
        json!(attachment_shape::kind(&file.mime_type, file.filename.as_deref())),
      );
      shape::put_file_size(&mut card, file);
      Value::Object(card)
    })
    .collect();
  put(object, "attachments", Value::Array(cards));
  if files.len() > CARD_ATTACHMENTS {
    object.insert("attachments_more".into(), json!(files.len() - CARD_ATTACHMENTS));
  }
}

/// What a card shows to judge spam without opening the message: the newest message's `from` (name and full
/// address), `list_unsubscribe: true` when it has that header, and `reply_to` when it differs from the sender.
pub(crate) fn put_sender(object: &mut Map<String, Value>, message: &MessageDetail) {
  let envelope = &message.envelope;
  if let Some(from) = envelope.from.first() {
    put(object, "from", json!(shape::address(from)));
  }
  put(object, "list_unsubscribe", json!(envelope.list_unsubscribe.is_some()));
  let differs = envelope.reply_to.iter().any(|reply| {
    !envelope
      .from
      .iter()
      .any(|from| from.address.eq_ignore_ascii_case(&reply.address))
  });
  if differs {
    put(object, "reply_to", shape::addresses(&envelope.reply_to));
  }
}

/// A single-line snippet of new text (Markdown removed).
pub(crate) fn snippet(markdown: &str) -> String {
  content::snippet(markdown, SNIPPET_CHARS)
}

/// The message's new text, or why there is none: `not_cached_yet`, `fetch_failed`, or `no_text`.
pub(crate) fn body_text(detail: &MessageDetail) -> Result<&str, &'static str> {
  match (&detail.body, detail.body_state) {
    (_, BodyState::Missing) => Err("not_cached_yet"),
    (_, BodyState::Failed) => Err("fetch_failed"),
    (Some(body), _) if !body.markdown.trim().is_empty() => Ok(body.markdown.as_str()),
    _ => Err("no_text"),
  }
}

/// One response's bodies: the shared budget, and which cards could show no text.
#[derive(Default)]
pub(crate) struct Bodies {
  used: usize,
  omitted: usize,
  unavailable: usize,
}

impl Bodies {
  /// Adds what a card shows of its message's text: `snippet` when `snippet` is set, `body` (compact, at most
  /// 1,200 characters, `body_truncated` when cut) when `include_body` is set and the budget lasts, or
  /// `body_unavailable` with `body_unavailable_reason` when the text is wanted but missing.
  pub(crate) fn put(
    &mut self,
    object: &mut Map<String, Value>,
    text: Result<&str, &'static str>,
    snippet_wanted: bool,
    include_body: bool,
  ) {
    match text {
      Ok(markdown) => {
        if snippet_wanted {
          put(object, "snippet", json!(snippet(markdown)));
        }
        if include_body {
          self.put_body(object, markdown);
        }
      }
      Err(reason) if snippet_wanted || include_body => {
        self.unavailable += 1;
        object.insert("body_unavailable".into(), json!(true));
        object.insert("body_unavailable_reason".into(), json!(reason));
      }
      Err(_) => {}
    }
  }

  fn put_body(&mut self, object: &mut Map<String, Value>, markdown: &str) {
    let (body, truncated) = compact::compact(markdown, CARD_BODY_CHARS);
    if body.is_empty() {
      return;
    }
    let chars = body.chars().count();
    if self.used + chars > PAGE_BODY_CHARS {
      self.omitted += 1;
      return;
    }
    self.used += chars;
    object.insert("body".into(), json!(body));
    if truncated {
      object.insert("body_truncated".into(), json!(true));
    }
  }

  /// `omitted_bodies`/`omitted_hint` when the budget ran out, and `body_unavailable_hint` when cards had no text.
  pub(crate) fn finish(&self, object: &mut Map<String, Value>, item: &str) {
    if self.omitted > 0 {
      object.insert("omitted_bodies".into(), json!(self.omitted));
      object.insert(
        "omitted_hint".into(),
        json!(format!(
          "{} {item} carry no body to keep this response short; pass a smaller limit, or read them with \
           mail_get_message or mail_get_thread",
          self.omitted
        )),
      );
    }
    if self.unavailable > 0 {
      object.insert(
        "body_unavailable_hint".into(),
        json!(format!(
          "{} {item} show no text (see body_unavailable_reason: not_cached_yet means it was not downloaded in \
           time, fetch_failed that it could not be read, no_text that it has none); read one with \
           mail_get_message, which fetches it from the server",
          self.unavailable
        )),
      );
    }
  }
}

#[cfg(test)]
mod tests {
  use abridge_mail_store::AttachmentInfo;
  use serde_json::{Map, json};

  use super::{Bodies, put_attachments};

  #[test]
  fn caps_attachment_cards_and_skips_inline_images() {
    let files: Vec<AttachmentInfo> = (0..7)
      .map(|n| AttachmentInfo {
        id: n + 1,
        filename: Some(format!("photo{n}.jpg")),
        mime_type: "image/jpeg".into(),
        size: Some(10),
        inline: n == 0,
        message_id: 1,
        part_path: format!("{}", n + 2),
        content_id: None,
        has_bytes: false,
        has_text: false,
      })
      .collect();
    let mut card = Map::new();
    put_attachments(&mut card, "ab12cd34", files.iter());
    assert_eq!(card["attachments"].as_array().unwrap().len(), 5);
    assert_eq!(card["attachments"][0]["attachment_identifier"], "ab12cd34.f2");
    assert_eq!(card["attachments"][0]["kind"], "photo");
    assert_eq!(card["attachments"][0]["file_size"], 10);
    assert_eq!(card["attachments_more"], 1);
  }

  #[test]
  fn bodies_are_capped_per_card_and_per_page() {
    let mut bodies = Bodies::default();
    let mut card = Map::new();
    bodies.put(&mut card, Ok(&"a".repeat(2_500)), false, true);
    assert_eq!(card["body"].as_str().unwrap().len(), 1_200);
    assert_eq!(card["body_truncated"], json!(true));
    for _ in 0..40 {
      bodies.put(&mut Map::new(), Ok(&"b".repeat(1_200)), false, true);
    }
    let mut page = Map::new();
    bodies.finish(&mut page, "threads");
    assert!(page["omitted_bodies"].as_u64().unwrap() > 0);
    assert!(page["omitted_hint"].as_str().unwrap().contains("smaller limit"));
  }

  #[test]
  fn missing_text_is_flagged_with_a_reason() {
    let mut bodies = Bodies::default();
    let mut card = Map::new();
    bodies.put(&mut card, Err("not_cached_yet"), true, false);
    assert_eq!(card["body_unavailable"], true);
    assert_eq!(card["body_unavailable_reason"], "not_cached_yet");
    let mut quiet = Map::new();
    bodies.put(&mut quiet, Err("no_text"), false, false);
    assert!(quiet.is_empty());
    let mut page = Map::new();
    bodies.finish(&mut page, "messages");
    assert!(
      page["body_unavailable_hint"]
        .as_str()
        .unwrap()
        .contains("mail_get_message")
    );
  }
}
