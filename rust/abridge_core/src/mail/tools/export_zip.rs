//! The zip of an export: the files the export wrote, deflated, under their relative paths (forward slashes, never
//! absolute or `..`). Inputs are opened without following links and must be regular files; the zip itself is a new
//! file (0600, never an existing one). Classic zip only (no Zip64): the export's size and count caps keep it under
//! 4 GiB and 65,535 entries.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use flate2::Compression;
use flate2::Crc;
use flate2::write::DeflateEncoder;

/// Most entries a classic zip holds.
pub(crate) const MAX_ZIP_ENTRIES: usize = 65_535;

/// `O_NOFOLLOW` (the same values `private_dir` uses).
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0000_0100;
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const O_NOFOLLOW: i32 = 0x8000;
#[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
const O_NOFOLLOW: i32 = 0x2_0000;

/// Writes `entries` (`(relative name, file on disk)`) to a new zip at `output`; returns its size.
pub(crate) fn write_zip(output: &Path, entries: &[(String, &Path)]) -> io::Result<u64> {
  if entries.len() > MAX_ZIP_ENTRIES {
    return Err(io::Error::new(ErrorKind::InvalidInput, "too many files for one zip"));
  }
  if !entries.iter().all(|(name, _)| safe_name(name)) {
    return Err(io::Error::new(ErrorKind::InvalidInput, "unsafe entry name"));
  }
  let file = OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(0o600)
    .custom_flags(O_NOFOLLOW)
    .open(output)?;
  let mut out = Counting {
    inner: BufWriter::new(file),
    written: 0,
  };
  let (time, date) = dos_now();
  let mut central = Vec::new();
  for (name, path) in entries {
    let offset = offset32(out.written)?;
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).map_err(|_| too_big())?;
    // Local header; sizes and CRC follow in a data descriptor (flag bit 3), names are UTF-8 (bit 11).
    out.write_all(&0x0403_4b50u32.to_le_bytes())?;
    write_common(&mut out, time, date)?;
    out.write_all(&[0u8; 12])?;
    out.write_all(&name_len.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?;
    out.write_all(name_bytes)?;
    let (crc, compressed, size) = deflate_file(path, &mut out)?;
    out.write_all(&0x0807_4b50u32.to_le_bytes())?;
    for value in [crc, compressed, size] {
      out.write_all(&value.to_le_bytes())?;
    }
    central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    central.extend_from_slice(&0x031Eu16.to_le_bytes()); // made by: Unix, spec 3.0
    let mut common = Vec::new();
    write_common(&mut common, time, date)?;
    central.extend_from_slice(&common);
    for value in [crc, compressed, size] {
      central.extend_from_slice(&value.to_le_bytes());
    }
    central.extend_from_slice(&name_len.to_le_bytes());
    central.extend_from_slice(&[0u8; 8]); // extra, comment, disk, internal attributes
    central.extend_from_slice(&(0o100_600u32 << 16).to_le_bytes()); // regular file, 0600
    central.extend_from_slice(&offset.to_le_bytes());
    central.extend_from_slice(name_bytes);
  }
  let central_offset = offset32(out.written)?;
  let central_size = u32::try_from(central.len()).map_err(|_| too_big())?;
  out.write_all(&central)?;
  let count = u16::try_from(entries.len()).map_err(|_| too_big())?;
  out.write_all(&0x0605_4b50u32.to_le_bytes())?;
  out.write_all(&[0u8; 4])?;
  out.write_all(&count.to_le_bytes())?;
  out.write_all(&count.to_le_bytes())?;
  out.write_all(&central_size.to_le_bytes())?;
  out.write_all(&central_offset.to_le_bytes())?;
  out.write_all(&0u16.to_le_bytes())?;
  out.inner.flush()?;
  out.inner.get_ref().sync_all()?;
  Ok(out.written)
}

/// Version needed, flags, method, time, date.
fn write_common(out: &mut impl Write, time: u16, date: u16) -> io::Result<()> {
  for value in [20u16, 0x0808, 8, time, date] {
    out.write_all(&value.to_le_bytes())?;
  }
  Ok(())
}

fn deflate_file(path: &Path, out: &mut Counting) -> io::Result<(u32, u32, u32)> {
  let mut input = OpenOptions::new().read(true).custom_flags(O_NOFOLLOW).open(path)?;
  if !input.metadata()?.is_file() {
    return Err(io::Error::new(ErrorKind::InvalidInput, "not a regular file"));
  }
  let start = out.written;
  let mut crc = Crc::new();
  let mut encoder = DeflateEncoder::new(&mut *out, Compression::default());
  let mut buffer = vec![0u8; 64 * 1024];
  loop {
    let read = input.read(&mut buffer)?;
    if read == 0 {
      break;
    }
    crc.update(&buffer[..read]);
    encoder.write_all(&buffer[..read])?;
  }
  encoder.finish()?;
  let compressed = u32::try_from(out.written - start).map_err(|_| too_big())?;
  let size = crc.amount();
  Ok((crc.sum(), compressed, size))
}

/// A relative path of clean components joined by `/`.
fn safe_name(name: &str) -> bool {
  !name.is_empty()
    && !name.starts_with('/')
    && name
      .split('/')
      .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', '\0']))
}

fn offset32(value: u64) -> io::Result<u32> {
  u32::try_from(value).map_err(|_| too_big())
}

fn too_big() -> io::Error {
  io::Error::new(ErrorKind::InvalidInput, "the export is too large for one zip")
}

/// The current local time in MS-DOS form.
fn dos_now() -> (u16, u16) {
  let now = jiff::Zoned::now();
  let year = u16::try_from(now.year().clamp(1980, 2107) - 1980).unwrap_or(0);
  let month = u16::try_from(now.month()).unwrap_or(1);
  let day = u16::try_from(now.day()).unwrap_or(1);
  let hour = u16::try_from(now.hour()).unwrap_or(0);
  let minute = u16::try_from(now.minute()).unwrap_or(0);
  let second = u16::try_from(now.second()).unwrap_or(0);
  (
    (hour << 11) | (minute << 5) | (second / 2),
    (year << 9) | (month << 5) | day,
  )
}

/// Counts what passes through, for offsets and compressed sizes.
struct Counting {
  inner: BufWriter<File>,
  written: u64,
}

impl Write for Counting {
  fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
    let written = self.inner.write(buf)?;
    self.written += written as u64;
    Ok(written)
  }

  fn flush(&mut self) -> io::Result<()> {
    self.inner.flush()
  }
}
