//! MIME types from file headers (magic bytes), falling back to the file name's extension.

use std::path::Path;

/// MIME type of a file on disk: its header first, then its extension.
pub(crate) fn mime_type(path: &Path) -> &'static str {
  sniff_mime(path).unwrap_or_else(|| mime_from_extension(path))
}

/// MIME type of bytes with a file name: the header first, then the name's extension.
pub(crate) fn mime_of_bytes(bytes: &[u8], name: &str) -> &'static str {
  sniff_bytes(bytes).unwrap_or_else(|| mime_from_extension(Path::new(name)))
}

/// MIME type from the file header. Extension is not consulted.
pub(crate) fn sniff_mime(path: &Path) -> Option<&'static str> {
  let mut header = [0u8; 64];
  let mut file = crate::private_dir::open_attachment(path).ok()?;
  let read = std::io::Read::read(&mut file, &mut header).ok()?;
  sniff_bytes(&header[..read])
}

pub(crate) fn sniff_bytes(bytes: &[u8]) -> Option<&'static str> {
  if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
    return Some("image/jpeg");
  }
  if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
    return Some("image/png");
  }
  if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
    return Some("image/gif");
  }
  if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
    return Some("image/webp");
  }
  if bytes.starts_with(b"%PDF") {
    return Some("application/pdf");
  }
  if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
    return Some("image/tiff");
  }
  ftyp_mime(bytes)
}

/// ISO BMFF `ftyp` brands. HEIF/HEIC wins over a compatible MP4 brand in the same box.
fn ftyp_mime(bytes: &[u8]) -> Option<&'static str> {
  if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
    return None;
  }
  let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
  let end = if declared < 16 {
    bytes.len()
  } else {
    declared.min(bytes.len())
  };
  let mut heic = false;
  let mut heif = false;
  let mut quicktime = false;
  let mut audio = false;
  let mut mp4 = false;
  let mut offset = 8;
  while offset + 4 <= end {
    if offset != 12 {
      match &bytes[offset..offset + 4] {
        b"heic" | b"heix" => heic = true,
        b"mif1" | b"msf1" | b"hevc" => heif = true,
        b"qt  " => quicktime = true,
        b"M4A " | b"M4B " => audio = true,
        b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"mp71" | b"M4V " | b"dash" | b"iso5" | b"iso6" => mp4 = true,
        _ => {}
      }
    }
    offset += 4;
  }
  if heic {
    Some("image/heic")
  } else if heif {
    Some("image/heif")
  } else if quicktime {
    Some("video/quicktime")
  } else if audio {
    Some("audio/mp4")
  } else if mp4 {
    Some("video/mp4")
  } else {
    Some("application/octet-stream")
  }
}

pub(crate) fn mime_from_extension(path: &Path) -> &'static str {
  let extension = path
    .extension()
    .and_then(|value| value.to_str())
    .map(str::to_ascii_lowercase);
  match extension.as_deref() {
    Some("jpg" | "jpeg") => "image/jpeg",
    Some("png") => "image/png",
    Some("gif") => "image/gif",
    Some("webp") => "image/webp",
    Some("heic") => "image/heic",
    Some("heif") => "image/heif",
    Some("tif" | "tiff") => "image/tiff",
    Some("bmp") => "image/bmp",
    Some("pdf") => "application/pdf",
    Some("mov") => "video/quicktime",
    Some("mp4") => "video/mp4",
    Some("m4a") => "audio/mp4",
    Some("mp3") => "audio/mpeg",
    Some("wav") => "audio/wav",
    Some("txt") => "text/plain",
    Some("md" | "markdown") => "text/markdown",
    Some("csv") => "text/csv",
    Some("html" | "htm") => "text/html",
    Some("ics") => "text/calendar",
    Some("rtf") => "application/rtf",
    Some("json") => "application/json",
    Some("zip") => "application/zip",
    Some("doc") => "application/msword",
    Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    Some("xls") => "application/vnd.ms-excel",
    Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    Some("ppt") => "application/vnd.ms-powerpoint",
    Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    _ => "application/octet-stream",
  }
}

#[cfg(test)]
mod tests {
  use super::mime_of_bytes;

  #[test]
  fn bytes_win_over_the_name() {
    assert_eq!(mime_of_bytes(b"%PDF-1.7", "scan.jpg"), "application/pdf");
    assert_eq!(mime_of_bytes(b"plain words", "notes.TXT"), "text/plain");
    assert_eq!(mime_of_bytes(b"", "blob"), "application/octet-stream");
  }
}
