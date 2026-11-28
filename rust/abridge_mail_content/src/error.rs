//! Typed errors and non-fatal warnings.

use thiserror::Error;

/// Why an address was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AddressError {
  /// Nothing was given.
  #[error("the address is empty")]
  Empty,
  /// No `@` separates the local part from the domain.
  #[error("the address has no @")]
  MissingAt,
  /// The part before `@` has characters or dots an address cannot have.
  #[error("the part before @ is not valid")]
  InvalidLocalPart,
  /// The part after `@` is not a valid host name.
  #[error("the domain after @ is not valid")]
  InvalidDomain,
  /// The address or display name is longer than allowed.
  #[error("the address or name is too long")]
  TooLong,
  /// A line break or other control character appears in the name or address.
  #[error("the name or address contains a line break or control character")]
  ControlCharacter,
  /// The address has non-ASCII characters (internationalized addresses are not supported).
  #[error("the address has non-ASCII characters")]
  NonAscii,
  /// Brackets or quotes are unbalanced, or text surrounds the address.
  #[error("the address is malformed; write `Name <name@example.com>` or `name@example.com`")]
  Malformed,
}

/// Errors from parsing and decoding incoming mail. Nothing is ever changed or sent by these operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContentError {
  /// The input is larger than [`crate::Limits::max_message_bytes`].
  #[error("the message is {size} bytes, over the {max} byte limit; nothing was parsed")]
  MessageTooLarge {
    /// Input size in bytes.
    size: usize,
    /// Limit in bytes.
    max: usize,
  },
  /// The input has no header section, so it is not an RFC 5322 message.
  #[error("the input has no message headers; pass the full RFC 5322 message bytes")]
  NotAMessage,
  /// A part's transfer encoding could not be decoded.
  #[error("the part's `{encoding}` transfer encoding is corrupt and could not be decoded")]
  InvalidTransferEncoding {
    /// The declared `Content-Transfer-Encoding`.
    encoding: String,
  },
  /// A saved draft has no To, Cc or Bcc recipient, so it cannot be sent.
  #[error("the draft has no To, Cc or Bcc recipient; add one to the draft before sending; nothing was sent")]
  NoRecipients,
}

impl ContentError {
  /// Stable snake_case code for agent-facing errors.
  pub fn code(&self) -> &'static str {
    match self {
      Self::MessageTooLarge { .. } => "message_too_large",
      Self::NotAMessage => "not_a_message",
      Self::InvalidTransferEncoding { .. } => "invalid_transfer_encoding",
      Self::NoRecipients => "no_recipients",
    }
  }
}

/// Errors from composing an outgoing message. When one is returned nothing was built, saved or sent.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ComposeError {
  /// An address in `field` is not valid.
  #[error(
    "the {field} address `{value}` is not valid: {reason}; pass `Name <name@example.com>` or `name@example.com`; nothing was sent"
  )]
  InvalidAddress {
    /// Which field: `from`, `to`, `cc`, `bcc`.
    field: &'static str,
    /// The rejected value, with control characters escaped and cut to 100 characters.
    value: String,
    /// What is wrong with it.
    reason: AddressError,
  },
  /// A header value contains a line break or control character that could inject headers.
  #[error("the {field} contains a line break or control character; remove it; nothing was sent")]
  HeaderInjection {
    /// Which field: `subject`, `from`, `to`, `attachment filename`, `references`, ...
    field: &'static str,
  },
  /// A header value is longer than [`crate::Limits::max_header_chars`].
  #[error("the {field} is {chars} characters, over the {max} character limit; shorten it; nothing was sent")]
  HeaderTooLong {
    /// Which field.
    field: &'static str,
    /// Its length in characters.
    chars: usize,
    /// Limit in characters.
    max: usize,
  },
  /// No To, Cc or Bcc recipient was given for a message to send.
  #[error("there is no To, Cc or Bcc recipient; pass at least one; nothing was sent")]
  NoRecipients,
  /// More recipients than [`crate::Limits::max_recipients`].
  #[error("there are {count} recipients, over the {max} limit; send to fewer people; nothing was sent")]
  TooManyRecipients {
    /// Number of distinct recipients.
    count: usize,
    /// Limit.
    max: usize,
  },
  /// The built message is larger than [`crate::Limits::max_outgoing_bytes`].
  #[error(
    "the message would be {size} bytes, over the {max} byte limit; attach fewer or smaller files; nothing was sent"
  )]
  MessageTooLarge {
    /// Encoded size in bytes.
    size: usize,
    /// Limit in bytes.
    max: usize,
  },
  /// An attachment's MIME type is not `type/subtype`.
  #[error("attachment {index} has MIME type `{mime_type}`, which is not `type/subtype`; nothing was sent")]
  InvalidAttachmentType {
    /// Zero-based attachment index.
    index: usize,
    /// The rejected type, cut to 100 characters.
    mime_type: String,
  },
  /// `message_id_domain` is not a host name.
  #[error("the message id domain is not a host name such as `example.com`; nothing was sent")]
  InvalidMessageIdDomain,
}

impl ComposeError {
  /// Stable snake_case code for agent-facing errors.
  pub fn code(&self) -> &'static str {
    match self {
      Self::InvalidAddress { .. } => "invalid_address",
      Self::HeaderInjection { .. } => "header_injection",
      Self::HeaderTooLong { .. } => "header_too_long",
      Self::NoRecipients => "no_recipients",
      Self::TooManyRecipients { .. } => "too_many_recipients",
      Self::MessageTooLarge { .. } => "message_too_large",
      Self::InvalidAttachmentType { .. } => "invalid_attachment_type",
      Self::InvalidMessageIdDomain => "invalid_message_id_domain",
    }
  }
}

/// Something was cut, skipped or decoded approximately while reading a message. The rest of the result is valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
  /// The HTML body was longer than [`crate::Limits::max_html_bytes`] and was cut before conversion.
  HtmlTruncated,
  /// The plain text body was longer than [`crate::Limits::max_text_bytes`] and was cut.
  TextTruncated,
  /// The Markdown output was longer than [`crate::Limits::max_markdown_bytes`] and was cut.
  MarkdownTruncated,
  /// HTML nesting was deeper than [`crate::Limits::max_html_depth`]; the deepest content is flat text.
  HtmlDepthLimit,
  /// The message has more than [`crate::Limits::max_parts`] parts; the rest were ignored.
  PartLimit,
  /// Multipart nesting was deeper than [`crate::Limits::max_mime_depth`]; deeper parts were ignored.
  MimeDepthLimit,
  /// An address header had more than [`crate::Limits::max_addresses`] addresses; the rest were dropped.
  AddressLimit,
  /// The calendar part was larger than [`crate::Limits::max_calendar_bytes`] and was not summarized.
  CalendarTooLarge,
  /// A part declared a charset that is not supported; it was decoded as UTF-8 with replacement characters.
  UnknownCharset {
    /// The declared charset.
    charset: String,
  },
  /// A part's encoding was corrupt; its content was recovered on a best-effort basis.
  EncodingProblem {
    /// IMAP-style part path, such as `1.2`.
    part_path: String,
  },
}

impl Warning {
  /// Stable snake_case code.
  pub fn code(&self) -> &'static str {
    match self {
      Self::HtmlTruncated => "html_truncated",
      Self::TextTruncated => "text_truncated",
      Self::MarkdownTruncated => "markdown_truncated",
      Self::HtmlDepthLimit => "html_depth_limit",
      Self::PartLimit => "part_limit",
      Self::MimeDepthLimit => "mime_depth_limit",
      Self::AddressLimit => "address_limit",
      Self::CalendarTooLarge => "calendar_too_large",
      Self::UnknownCharset { .. } => "unknown_charset",
      Self::EncodingProblem { .. } => "encoding_problem",
    }
  }
}

pub(crate) fn push_warning(warnings: &mut Vec<Warning>, warning: Warning) {
  if !warnings.contains(&warning) {
    tracing::debug!(code = warning.code(), "mail content limit or decoding warning");
    warnings.push(warning);
  }
}
