//! Mailbox role detection: SPECIAL-USE attributes first, then well-known names (iCloud, Gmail,
//! Outlook, Dovecot defaults, Portuguese and Spanish localizations).

use super::types::{Mailbox, MailboxRole};

/// Lower-cased leaf names per role, most specific first.
const NAMES: &[(MailboxRole, &[&str])] = &[
  (
    MailboxRole::Sent,
    &[
      "sent messages",
      "sent items",
      "sent mail",
      "sent",
      "itens enviados",
      "enviados",
      "enviadas",
    ],
  ),
  (
    MailboxRole::Drafts,
    &["drafts", "draft", "rascunhos", "rascunho", "borradores"],
  ),
  (
    MailboxRole::Trash,
    &[
      "deleted messages",
      "deleted items",
      "trash",
      "bin",
      "deleted",
      "lixeira",
      "itens excluídos",
      "papelera",
    ],
  ),
  (
    MailboxRole::Junk,
    &[
      "junk",
      "spam",
      "junk e-mail",
      "junk email",
      "bulk mail",
      "lixo eletrônico",
      "correo no deseado",
    ],
  ),
  (
    MailboxRole::Archive,
    &["archive", "archives", "arquivo", "arquivos", "archivo", "all mail"],
  ),
];

const ROLES: [MailboxRole; 5] = [
  MailboxRole::Sent,
  MailboxRole::Drafts,
  MailboxRole::Trash,
  MailboxRole::Junk,
  MailboxRole::Archive,
];

/// Assigns `role` on every mailbox; each role goes to at most one mailbox.
pub(crate) fn assign_roles(mailboxes: &mut [Mailbox]) {
  for mailbox in mailboxes.iter_mut() {
    mailbox.role = mailbox.name.eq_ignore_ascii_case("INBOX").then_some(MailboxRole::Inbox);
  }
  for role in ROLES {
    let chosen = by_attribute(mailboxes, role).or_else(|| by_name(mailboxes, role));
    if let Some(index) = chosen
      && let Some(mailbox) = mailboxes.get_mut(index)
    {
      mailbox.role = Some(role);
    }
  }
}

fn by_attribute(mailboxes: &[Mailbox], role: MailboxRole) -> Option<usize> {
  let attribute = role.special_use_attribute()?;
  let has = |mailbox: &Mailbox, name: &str| mailbox.attributes.iter().any(|a| a.eq_ignore_ascii_case(name));
  let unassigned = |mailbox: &Mailbox| mailbox.selectable && mailbox.role.is_none();
  mailboxes
    .iter()
    .position(|m| unassigned(m) && has(m, attribute))
    .or_else(|| {
      // Gmail has no \Archive; archiving there means All Mail.
      (role == MailboxRole::Archive)
        .then(|| mailboxes.iter().position(|m| unassigned(m) && has(m, "\\All")))
        .flatten()
    })
}

fn by_name(mailboxes: &[Mailbox], role: MailboxRole) -> Option<usize> {
  let names = NAMES.iter().find(|(r, _)| *r == role).map(|(_, names)| *names)?;
  for wanted in names {
    let found = mailboxes.iter().position(|mailbox| {
      mailbox.selectable
        && mailbox.role.is_none()
        && leaf_if_top_level(mailbox).is_some_and(|leaf| leaf.to_lowercase() == *wanted)
    });
    if found.is_some() {
      return found;
    }
  }
  None
}

/// The leaf name when the mailbox sits at the top level, under `INBOX` (Courier/Cyrus
/// namespaces), or under Gmail's `[Gmail]`/`[Google Mail]` folder.
fn leaf_if_top_level(mailbox: &Mailbox) -> Option<&str> {
  let Some(delimiter) = mailbox.delimiter.as_deref().filter(|d| !d.is_empty()) else {
    return Some(&mailbox.name);
  };
  let mut parts = mailbox.name.split(delimiter);
  let first = parts.next()?;
  match (parts.next(), parts.next()) {
    (None, _) => Some(first),
    (Some(leaf), None)
      if first.eq_ignore_ascii_case("INBOX")
        || first.eq_ignore_ascii_case("[Gmail]")
        || first.eq_ignore_ascii_case("[Google Mail]") =>
    {
      Some(leaf)
    }
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn mailbox(name: &str, attributes: &[&str]) -> Mailbox {
    Mailbox {
      name: name.to_owned(),
      delimiter: Some("/".to_owned()),
      attributes: attributes.iter().map(|a| (*a).to_owned()).collect(),
      role: None,
      selectable: !attributes.contains(&"\\Noselect"),
    }
  }

  fn role_of(mailboxes: &[Mailbox], name: &str) -> Option<MailboxRole> {
    mailboxes.iter().find(|m| m.name == name).and_then(|m| m.role)
  }

  #[test]
  fn icloud_names_without_special_use() {
    let mut mailboxes = vec![
      mailbox("INBOX", &[]),
      mailbox("Sent Messages", &[]),
      mailbox("Deleted Messages", &[]),
      mailbox("Junk", &[]),
      mailbox("Archive", &[]),
      mailbox("Drafts", &[]),
      mailbox("Work/Sent", &[]),
    ];
    assign_roles(&mut mailboxes);
    assert_eq!(role_of(&mailboxes, "INBOX"), Some(MailboxRole::Inbox));
    assert_eq!(role_of(&mailboxes, "Sent Messages"), Some(MailboxRole::Sent));
    assert_eq!(role_of(&mailboxes, "Deleted Messages"), Some(MailboxRole::Trash));
    assert_eq!(role_of(&mailboxes, "Junk"), Some(MailboxRole::Junk));
    assert_eq!(role_of(&mailboxes, "Archive"), Some(MailboxRole::Archive));
    assert_eq!(role_of(&mailboxes, "Drafts"), Some(MailboxRole::Drafts));
    assert_eq!(role_of(&mailboxes, "Work/Sent"), None);
  }

  #[test]
  fn special_use_beats_names() {
    let mut mailboxes = vec![
      mailbox("Sent", &[]),
      mailbox("Outbox Copies", &["\\Sent"]),
      mailbox("[Gmail]", &["\\Noselect"]),
      mailbox("[Gmail]/All Mail", &["\\All"]),
      mailbox("[Gmail]/Spam", &[]),
    ];
    assign_roles(&mut mailboxes);
    assert_eq!(role_of(&mailboxes, "Outbox Copies"), Some(MailboxRole::Sent));
    assert_eq!(role_of(&mailboxes, "Sent"), None);
    assert_eq!(role_of(&mailboxes, "[Gmail]/All Mail"), Some(MailboxRole::Archive));
    assert_eq!(role_of(&mailboxes, "[Gmail]/Spam"), Some(MailboxRole::Junk));
  }

  #[test]
  fn localized_and_inbox_namespace() {
    let mut mailboxes = vec![
      Mailbox {
        delimiter: Some(".".to_owned()),
        ..mailbox("INBOX.Itens Enviados", &[])
      },
      Mailbox {
        delimiter: Some(".".to_owned()),
        ..mailbox("INBOX.Lixeira", &[])
      },
    ];
    assign_roles(&mut mailboxes);
    assert_eq!(role_of(&mailboxes, "INBOX.Itens Enviados"), Some(MailboxRole::Sent));
    assert_eq!(role_of(&mailboxes, "INBOX.Lixeira"), Some(MailboxRole::Trash));
  }
}
