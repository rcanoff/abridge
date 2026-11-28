//! Self-contained HTML page of one message, or of several one after another, for viewing or printing.
//!
//! By default the page loads nothing: a Content Security Policy allows only `data:` images and inline styles, the
//! email HTML is sanitized with `ammonia` (scripts, forms, embeds, event handlers and remote `src` URLs removed),
//! `cid:` images are inlined as `data:` URIs, and remote images lose their `src`. With
//! [`ExportOptions::remote_images`] the `https:` image sources stay and the policy allows `https:` images (nothing
//! else remote: no plain `http:`, styles, fonts, frames, or scripts).

use std::collections::{HashMap, HashSet};

use ammonia::{Builder, UrlRelative};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::address::Address;
use crate::datetime::format_human;
use crate::message::ParsedMessage;
use crate::render::escape_html;

/// The Content Security Policy every exported page carries by default.
pub const EXPORT_CSP: &str =
  "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/// The policy of a page exported with remote images: `https:` images too, nothing else remote.
pub const EXPORT_CSP_REMOTE_IMAGES: &str =
  "default-src 'none'; img-src data: https:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/// How a page is exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportOptions {
  /// Keep `https:` image sources (the renderer then contacts the senders' servers).
  pub remote_images: bool,
}

impl ExportOptions {
  /// The page's Content Security Policy.
  #[must_use]
  pub const fn csp(self) -> &'static str {
    if self.remote_images {
      EXPORT_CSP_REMOTE_IMAGES
    } else {
      EXPORT_CSP
    }
  }
}

const INLINE_IMAGE_TYPES: &[&str] = &[
  "image/png",
  "image/jpeg",
  "image/jpg",
  "image/gif",
  "image/webp",
  "image/bmp",
];

const STYLE_PROPERTIES: &[&str] = &[
  "color",
  "background-color",
  "font",
  "font-family",
  "font-size",
  "font-style",
  "font-weight",
  "line-height",
  "letter-spacing",
  "text-align",
  "text-decoration",
  "text-transform",
  "vertical-align",
  "white-space",
  "margin",
  "margin-top",
  "margin-right",
  "margin-bottom",
  "margin-left",
  "padding",
  "padding-top",
  "padding-right",
  "padding-bottom",
  "padding-left",
  "border",
  "border-top",
  "border-right",
  "border-bottom",
  "border-left",
  "border-color",
  "border-style",
  "border-width",
  "border-collapse",
  "border-spacing",
  "border-radius",
  "width",
  "max-width",
  "min-width",
  "height",
  "max-height",
  "display",
  "list-style-type",
];

/// Header rows shown above the message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExportHeader {
  /// Subject.
  pub subject: Option<String>,
  /// From.
  pub from: Vec<Address>,
  /// To.
  pub to: Vec<Address>,
  /// Cc.
  pub cc: Vec<Address>,
  /// Date as display text.
  pub date: Option<String>,
}

impl ExportHeader {
  /// Header rows from the parsed message, with the date in UTC.
  pub fn from_message(message: &ParsedMessage) -> Self {
    Self {
      subject: message.headers.subject.clone(),
      from: message.headers.from.clone(),
      to: message.headers.to.clone(),
      cc: message.headers.cc.clone(),
      date: message.headers.date.map(format_human),
    }
  }
}

fn normalize_cid(cid: &str) -> String {
  cid
    .trim()
    .trim_start_matches('<')
    .trim_end_matches('>')
    .to_ascii_lowercase()
}

fn sanitize(html: &str, images: HashMap<String, String>, remote_images: bool) -> String {
  let mut builder = Builder::default();
  builder
    .add_tags(["font", "center", "big", "small"])
    .add_generic_attributes(["style", "align", "valign", "bgcolor", "width", "height", "dir"])
    .add_tag_attributes("font", ["color", "face", "size"])
    .add_tag_attributes("table", ["border", "cellpadding", "cellspacing"])
    .add_tag_attributes("td", ["colspan", "rowspan", "nowrap"])
    .add_tag_attributes("th", ["colspan", "rowspan", "nowrap"])
    .rm_tags(["area", "map"])
    .url_schemes(HashSet::from(["http", "https", "mailto", "tel", "cid", "data"]))
    .url_relative(UrlRelative::Deny)
    .filter_style_properties(STYLE_PROPERTIES.iter().copied().collect())
    .link_rel(Some("noopener noreferrer nofollow"))
    .attribute_filter(move |element, attribute, value| {
      let lower = value.trim().to_ascii_lowercase();
      match (element, attribute) {
        ("img", "src") => {
          if let Some(cid) = lower.strip_prefix("cid:") {
            images.get(&normalize_cid(cid)).map(|uri| uri.clone().into())
          } else if (lower.starts_with("data:image/") && !lower.starts_with("data:image/svg"))
            || (remote_images && lower.starts_with("https://"))
          {
            Some(value.into())
          } else {
            None
          }
        }
        (_, "href") => {
          let safe = ["http://", "https://", "mailto:", "tel:"]
            .iter()
            .any(|scheme| lower.starts_with(scheme));
          safe.then(|| value.into())
        }
        (_, "style") => {
          let dangerous = [
            "url(",
            "expression",
            "@import",
            "\\",
            "image-set",
            "-moz-binding",
            "behavior",
          ]
          .iter()
          .any(|needle| lower.contains(needle));
          (!dangerous).then(|| value.into())
        }
        _ => Some(value.into()),
      }
    });
  builder.clean(html).to_string()
}

fn address_cell(addresses: &[Address]) -> String {
  escape_html(&addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))
}

fn size_text(size: u64) -> String {
  if size >= 1024 * 1024 {
    format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
  } else if size >= 1024 {
    format!("{} KB", size.div_ceil(1024))
  } else {
    format!("{size} bytes")
  }
}

/// A self-contained, sanitized HTML page of the message: header table (with the attachments), then the body.
pub fn export_html(message: &ParsedMessage, header: &ExportHeader) -> String {
  export_html_with(message, header, ExportOptions::default())
}

/// [`export_html`] with `options`.
pub fn export_html_with(message: &ParsedMessage, header: &ExportHeader, options: ExportOptions) -> String {
  let title = header.subject.as_deref().unwrap_or("Message");
  export_document(title, &[export_section(message, header, options)], options)
}

/// One message as a `<section>` for [`export_document`]: its header table (Subject, From, To, Cc, Date,
/// Attachments), then its sanitized body.
pub fn export_section(message: &ParsedMessage, header: &ExportHeader, options: ExportOptions) -> String {
  let images: HashMap<String, String> = message
    .attachments
    .iter()
    .filter(|attachment| INLINE_IMAGE_TYPES.contains(&attachment.mime_type.as_str()))
    .filter_map(|attachment| {
      let cid = attachment.content_id.as_deref()?;
      Some((
        normalize_cid(cid),
        format!(
          "data:{};base64,{}",
          attachment.mime_type,
          STANDARD.encode(&attachment.bytes)
        ),
      ))
    })
    .collect();
  let body = match (&message.html_source, &message.plain_source) {
    (Some(html), _) => sanitize(html, images, options.remote_images),
    (None, Some(plain)) => format!("<pre class=\"abridge-plain\">{}</pre>", escape_html(plain)),
    (None, None) => format!(
      "<pre class=\"abridge-plain\">{}</pre>",
      escape_html(&message.body.full_markdown())
    ),
  };
  let mut rows = String::new();
  let mut row = |label: &str, value: String| {
    if !value.is_empty() {
      rows.push_str(&format!("<tr><th>{label}</th><td>{value}</td></tr>"));
    }
  };
  row("Subject", escape_html(header.subject.as_deref().unwrap_or_default()));
  row("From", address_cell(&header.from));
  row("To", address_cell(&header.to));
  row("Cc", address_cell(&header.cc));
  row("Date", escape_html(header.date.as_deref().unwrap_or_default()));
  let attachments: Vec<String> = message
    .attachments
    .iter()
    .filter(|attachment| !attachment.inline)
    .map(|attachment| {
      format!(
        "{} <span class=\"abridge-meta\">({}, {})</span>",
        escape_html(&attachment.filename),
        escape_html(&attachment.mime_type),
        size_text(attachment.size)
      )
    })
    .collect();
  row("Attachments", attachments.join("<br>"));
  format!(
    "<section class=\"abridge-message\"><table class=\"abridge-headers\">{rows}</table><hr>\
     <div class=\"abridge-body\">{body}</div></section>"
  )
}

/// A page of `sections` from [`export_section`] in order, each after the first starting on a new printed page.
/// `options` must be the ones the sections were made with: it sets the page's Content Security Policy.
pub fn export_document(title: &str, sections: &[String], options: ExportOptions) -> String {
  let title = escape_html(title);
  let csp = options.csp();
  let sections = sections.concat();
  format!(
    "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
     <meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">\
     <meta name=\"referrer\" content=\"no-referrer\"><title>{title}</title><style>\
     body{{font-family:-apple-system,Helvetica,Arial,sans-serif;margin:24px;color:#111}}\
     section.abridge-message+section.abridge-message{{break-before:page;page-break-before:always}}\
     table.abridge-headers{{border-collapse:collapse;margin-bottom:12px}}\
     table.abridge-headers th{{text-align:right;padding:2px 12px 2px 0;color:#666;font-weight:normal;vertical-align:top}}\
     table.abridge-headers td{{padding:2px 0}}\
     pre.abridge-plain{{white-space:pre-wrap;font-family:inherit}}\
     .abridge-meta{{color:#666}}img{{max-width:100%}}\
     </style></head><body>{sections}</body></html>\n"
  )
}
