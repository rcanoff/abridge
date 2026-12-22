use std::fs::{DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;

use abridge_remote::MAX_ADDRESS;
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use tailcat_rust::{Address, Identity};
use zeroize::Zeroizing;

use crate::{Error, parse_address};

pub(super) struct Profile {
  directory: File,
  name: String,
  staging: String,
}

impl Profile {
  pub(super) fn at(home: &Path, name: &str) -> Result<Self, Error> {
    if !(1..=64).contains(&name.len())
      || !name.as_bytes()[0].is_ascii_alphanumeric()
      || !name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
      return Err(Error::Name);
    }
    if !home.is_absolute() {
      return Err(Error::Profile);
    }
    let path = home.join(".abridge-connect");
    if let Err(error) = DirBuilder::new().mode(0o700).create(&path)
      && error.kind() != io::ErrorKind::AlreadyExists
    {
      return Err(Error::Profile);
    }
    let directory = File::from(
      fs::open(
        path,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
      )
      .map_err(|_| Error::Profile)?,
    );
    check_private(&directory, 0o700)?;
    Ok(Self {
      directory,
      name: format!("{name}.key"),
      staging: format!(".{name}.pending"),
    })
  }

  pub(super) fn ensure_new(&self) -> Result<(), Error> {
    match fs::statat(&self.directory, &self.name, AtFlags::SYMLINK_NOFOLLOW) {
      Err(Errno::NOENT) => Ok(()),
      Err(_) => Err(Error::Profile),
      Ok(_) => Err(Error::Exists),
    }
  }

  // Keep the directory pinned throughout approval. A path swap must not redirect a write or rollback.
  fn locked(&self, name: &str, flags: OFlags) -> Result<File, Error> {
    let file = File::from(
      fs::openat(
        &self.directory,
        name,
        flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::RUSR | Mode::WUSR,
      )
      .map_err(|_| Error::Profile)?,
    );
    check_private(&file, 0o600)?;
    file.try_lock().map_err(|error| match error {
      std::fs::TryLockError::WouldBlock => Error::Busy,
      std::fs::TryLockError::Error(_) => Error::Profile,
    })?;
    if !self.matches(name, &file) {
      return Err(Error::Profile);
    }
    Ok(file)
  }

  fn matches(&self, name: &str, file: &File) -> bool {
    matches!(
      (fs::statat(&self.directory, name, AtFlags::SYMLINK_NOFOLLOW), fs::fstat(file)),
      (Ok(current), Ok(created)) if current.st_dev == created.st_dev && current.st_ino == created.st_ino
    )
  }

  // The caller must retain the descriptor for the whole connection. One identity has one Tailcat route.
  pub(super) fn load(&self) -> Result<(Identity, Address, File), Error> {
    let mut file = self.locked(&self.name, OFlags::RDONLY)?;
    let mut secret = Zeroizing::new([0; 32]);
    file.read_exact(&mut *secret).map_err(|_| Error::Profile)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_ADDRESS + 1));
    (&mut file)
      .take((MAX_ADDRESS + 1) as u64)
      .read_to_end(&mut bytes)
      .map_err(|_| Error::Profile)?;
    let identity = Identity::from_secret(*secret).map_err(|_| Error::Profile)?;
    let address = parse_address(&bytes).ok_or(Error::Profile)?;
    Ok((identity, address, file))
  }

  pub(super) fn save(&self, identity: &Identity, address: &[u8]) -> Result<Pending<'_>, Error> {
    self.ensure_new()?;
    // A killed process may leave a staging file. It is never loadable as a profile.
    let file = self.locked(&self.staging, OFlags::WRONLY | OFlags::CREATE)?;
    file.set_len(0).map_err(|_| Error::Profile)?;
    let mut pending = Pending {
      profile: self,
      file,
      confirmed: false,
    };
    let file = &mut pending.file;
    self.ensure_new()?;
    // Fixed-width private identity followed by the approved classic address, never the invitation.
    let secret = Zeroizing::new(identity.export_secret());
    file
      .write_all(&secret[..])
      .and_then(|()| file.write_all(address))
      .and_then(|()| file.sync_all())
      .map_err(|_| Error::Profile)?;
    Ok(pending)
  }
}

fn check_private(file: &File, mode: u32) -> Result<(), Error> {
  let metadata = file.metadata().map_err(|_| Error::Profile)?;
  if metadata.uid() != rustix::process::geteuid().as_raw()
    || metadata.mode() & 0o777 != mode
    || (mode == 0o600 && (!metadata.is_file() || metadata.nlink() != 1))
  {
    return Err(Error::Profile);
  }
  Ok(())
}

pub(super) struct Pending<'a> {
  profile: &'a Profile,
  file: File,
  confirmed: bool,
}

impl Pending<'_> {
  pub(super) fn confirm(mut self) -> Result<(), Error> {
    let profile = self.profile;
    if !profile.matches(&profile.staging, &self.file) {
      return Err(Error::Profile);
    }
    fs::renameat_with(
      &profile.directory,
      &profile.staging,
      &profile.directory,
      &profile.name,
      RenameFlags::NOREPLACE,
    )
    .map_err(|error| {
      if error == Errno::EXIST {
        Error::Exists
      } else {
        Error::Profile
      }
    })?;
    self.confirmed = true;
    Ok(())
  }
}

impl Drop for Pending<'_> {
  fn drop(&mut self) {
    if !self.confirmed && self.profile.matches(&self.profile.staging, &self.file) {
      let _ = fs::unlinkat(&self.profile.directory, &self.profile.staging, AtFlags::empty());
    }
  }
}

#[cfg(test)]
mod tests;
