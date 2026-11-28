//! `mail_get_attachment` `format` `image` (a viewable JPEG or the image itself) and `original` (the exported file).

use super::args;
use super::attachment_shape::{self, Delivered, Source};
use crate::attachment::export;
use crate::attachment::extract::EXTRACTION_MAX_BYTES;
use crate::attachment::vision;
use crate::mail::error::{MailError, MailResult};
use crate::rendition;
use crate::tool_output::{OutputFile, ToolOutput};

/// How `format` `image` answers for an attachment.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ImageChoice {
  PdfPage(u32),
  Rendition,
  Raw,
}

pub(super) fn image_choice(kind: &str, mime: &str, size: u64, page: Option<u32>) -> MailResult<ImageChoice> {
  if kind == "pdf" {
    return Ok(ImageChoice::PdfPage(page.unwrap_or(1)));
  }
  if kind != "photo" {
    return Err(MailError::new(
      "attachment_not_viewable",
      "format image is for an image or a PDF; use format markdown or original",
    ));
  }
  if page.is_some_and(|page| page > 1) {
    return Err(args::invalid(
      "page applies only to a PDF; this attachment is a single image",
    ));
  }
  Ok(if rendition::needs_rendition(mime, size) {
    ImageChoice::Rendition
  } else {
    ImageChoice::Raw
  })
}

pub(super) fn image(source: &Source, page: Option<u32>) -> MailResult<ToolOutput> {
  let bytes = source.bytes.as_slice();
  let (jpeg, rendition_kind, pdf_page) = match image_choice(source.kind, source.mime, bytes.len() as u64, page)? {
    ImageChoice::PdfPage(page) => {
      let (jpeg, count) = pdf_page_jpeg(bytes, page)?;
      let kind = jpeg.as_ref().map(|_| "jpeg_page");
      (jpeg, kind, kind.map(|_| (page, count)))
    }
    ImageChoice::Rendition => {
      let jpeg = rendition::jpeg_rendition_of_bytes(bytes);
      let kind = jpeg.as_ref().map(|_| "jpeg");
      (jpeg, kind, None)
    }
    ImageChoice::Raw => (None, None, None),
  };
  let file = match jpeg {
    Some(jpeg) => OutputFile {
      bytes: jpeg,
      mime_type: "image/jpeg",
      uri: source.uri(),
    },
    None => raw_file(source)?,
  };
  let delivered = Delivered {
    rendition: rendition_kind,
    page: pdf_page,
    ..Delivered::default()
  };
  Ok(ToolOutput {
    payload: attachment_shape::payload(source, "image", delivered),
    file: Some(file),
  })
}

/// One PDF page as JPEG with the page count, or `None` when only the whole file can be returned.
fn pdf_page_jpeg(bytes: &[u8], page: u32) -> MailResult<(Option<Vec<u8>>, Option<u32>)> {
  let rendered = if bytes.len() as u64 <= EXTRACTION_MAX_BYTES {
    rendition::jpeg_pdf_page(bytes, page)
  } else if page == 1 {
    rendition::PdfPage::Unrendered { page_count: None }
  } else {
    return Err(MailError::new(
      "extraction_too_large",
      format!(
        "the PDF is larger than {} MiB, so only page 1 can be rendered; use format original for the whole file",
        EXTRACTION_MAX_BYTES / 1024 / 1024
      ),
    ));
  };
  match rendered {
    rendition::PdfPage::Rendered { jpeg, page_count } => Ok((Some(jpeg), Some(page_count))),
    rendition::PdfPage::OutOfRange { page_count } => Err(vision::page_out_of_range(page, page_count).into()),
    // `sips` renders a PDF's first page directly, so page 1 survives a PDF `lopdf` cannot split.
    rendition::PdfPage::Unrendered { page_count } if page == 1 => {
      Ok((rendition::jpeg_rendition_of_bytes(bytes), page_count))
    }
    rendition::PdfPage::Unrendered { .. } => Err(vision::page_unrendered(page).into()),
  }
}

fn raw_file(source: &Source) -> MailResult<OutputFile> {
  if source.bytes.len() as u64 > rendition::MAX_RESOURCE_BYTES {
    return Err(crate::attachment::too_large().into());
  }
  Ok(OutputFile {
    bytes: source.bytes.clone(),
    mime_type: source.mime,
    uri: source.uri(),
  })
}

pub(super) fn original(source: &Source) -> MailResult<ToolOutput> {
  let path =
    export::export_bytes_in(&export::export_root(), &source.identifier, &source.name, &source.bytes).map_err(|_| {
      MailError::new(
        "export_failed",
        "could not write the attachment to the private export folder; nothing was changed",
      )
    })?;
  let file = (source.bytes.len() as u64 <= rendition::MAX_RESOURCE_BYTES).then(|| OutputFile {
    bytes: source.bytes.clone(),
    mime_type: source.mime,
    uri: crate::attachment::file_uri(&path),
  });
  let delivered = Delivered {
    file_path: Some(&path),
    ..Delivered::default()
  };
  Ok(ToolOutput {
    payload: attachment_shape::payload(source, "original", delivered),
    file,
  })
}
