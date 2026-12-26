//! Pure email content handling for ABridge: no I/O, no async, no network.
//!
//! Everything here treats mail as hostile input and is bounded by [`Limits`].
//!
//! Module map:
//! - [`message`]: [`parse`] a raw RFC 5322 message (via `mail-parser`) into [`ParsedMessage`]: decoded
//!   [`Headers`], a Markdown [`Body`], [`Attachment`]s with bytes, a snippet, and [`Warning`]s.
//!   [`parse_headers`] reads a header section alone.
//! - [`parts`]: the [`PartNode`] tree (from a parsed message or an IMAP `BODYSTRUCTURE`), [`plan_parts`] to choose
//!   body text parts and attachments, and [`decode_part`] for parts fetched one by one.
//! - [`body`]: [`build_body`] renders a [`PartPlan`] from decoded texts: picks one rendition of each
//!   `multipart/alternative`, converts it, summarizes calendar invites and bounces, and splits off quoted
//!   history and signature.
//! - `html`: email-tuned HTML to Markdown over a parsed DOM (layout tables flattened, data tables kept,
//!   hidden preheaders and tracking pixels dropped, `cid:` images as `attachment:<content_id>`).
//! - `plain`: `format=flowed` decoding and plain-text segmentation.
//! - `blocks`: quote and signature detection shared by both converters.
//! - [`calendar`]: `text/calendar` invitations as Markdown.
//! - [`thread`]: [`normalized_subject`], [`reference_chain`], reply and forward subjects.
//! - [`compose`]: [`compose()`] Markdown into `multipart/alternative` MIME with replies, forwards and
//!   attachments; [`reply_recipients`]; [`prepare_draft_for_sending`]; [`prepare_gmail_draft_for_sending`].
//! - [`address`]: [`Address`] parsing and validation.
//! - [`export`]: [`export_html`], a self-contained sanitized page with a strict Content Security Policy, and
//!   [`export_section`] / [`export_document`] for several messages on one page.
//!
//! Every function is synchronous and CPU-bound; callers on an async runtime should run large messages on a
//! blocking thread.

#![forbid(unsafe_code)]
#![cfg_attr(
  not(test),
  deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented
  )
)]
#![deny(clippy::dbg_macro, clippy::print_stdout, clippy::print_stderr)]

pub mod address;
mod blocks;
pub mod body;
pub mod calendar;
pub mod compose;
mod datetime;
mod dsn;
pub mod error;
pub mod export;
pub mod headers;
mod html;
mod limits;
pub mod message;
mod params;
pub mod parts;
mod plain;
mod render;
mod text;
pub mod thread;

pub use address::Address;
pub use body::{Body, BodyOutcome, BodySource, build_body, snippet};
pub use calendar::{Attendee, CalendarInvite};
pub use compose::{
  Composed, ForwardContext, Outgoing, OutgoingAttachment, Purpose, ReplyContext, ReplyRecipients, SendableMessage,
  compose, prepare_draft_for_sending, prepare_gmail_draft_for_sending, reply_recipients,
};
pub use error::{AddressError, ComposeError, ContentError, Warning};
pub use export::{
  EXPORT_CSP, EXPORT_CSP_REMOTE_IMAGES, ExportHeader, ExportOptions, export_document, export_html, export_html_with,
  export_section,
};
pub use headers::{AuthResult, Authentication, DkimSignature, HeaderReport, Hop, analyze_headers};
pub use limits::Limits;
pub use message::{Attachment, Headers, ListHeaders, ParsedMessage, parse, parse_headers};
pub use params::decode_part_filename;
pub use parts::{
  AttachmentInfo, BodyItem, DecodedPart, PartNode, PartPlan, TextKind, TextPartRef, decode_part, decode_transfer,
  plan_parts,
};
pub use thread::{
  forward_subject, is_forward_subject, is_reply_subject, normalized_subject, reference_chain, reply_subject,
};
