<br/>
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="icon/mark-dark.png">
    <img src="icon/mark.png" width="200px" alt="ABridge"></img>
  </picture>
</p>

<h1 align="center">ABridge</h1>

<p align="center">
  <strong>Apple frameworks and your mail, one local MCP endpoint on your Mac.</strong><br/>
  Reminders, Calendar, Contacts, Maps, Location, Vision, Notes, and Mail for AI agents.
</p>

<p align="center">
  <a href="https://github.com/rcanoff/abridge/releases">Download</a> ·
  <a href="#connect-your-mcp-client">Connect</a> ·
  <a href="#mcp-tools">Tools</a> ·
  <a href="CONTRIBUTING.md">Build</a>
</p>

<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-mcp-dark.png"><img src="docs/screenshots/settings-mcp.png" width="32%" alt="MCP settings: server status, endpoint, and bearer token"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-permissions-dark.png"><img src="docs/screenshots/settings-permissions.png" width="32%" alt="Permissions settings: per-provider macOS access, including Notes, and MCP toggles"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-diagnostics-dark.png"><img src="docs/screenshots/settings-diagnostics.png" width="32%" alt="Diagnostics settings: recent tool usage events"></picture>
</p>

ABridge is a macOS menu bar app that serves your Apple data and your mail accounts to MCP clients on `127.0.0.1`. It is never the system of record. Apple data is read and written through Apple's frameworks or, for Notes, the Notes app itself. Mail stays on its server: ABridge speaks IMAP and SMTP and keeps only an encrypted local cache for reading and search.

- **Local only.** Binds to loopback and requires a bearer token.
- **You choose what agents see.** Each Apple provider needs its macOS privacy permission, and mail needs an account you add. A per-capability toggle in Settings decides the rest: only enabled capabilities appear in `tools/list`. Reminder lists and calendars can be limited to a subset, and each mail account has its own switches for changes and for sending.
- **Built for agents.** Compact summaries for choosing an item, full detail for acting on it, rich text and email as Markdown, fuzzy search with match excerpts, and files as MCP content items instead of base64.

## Install

Requires macOS 26 or later on Apple silicon.

```sh
brew install --cask rcanoff/tap/abridge
```

Or download `ABridge-<version>.dmg` from [Releases](https://github.com/rcanoff/abridge/releases) and drag ABridge to Applications. Builds are Developer ID signed and notarized, and update themselves through Sparkle (**Check for Updates…** in the menu bar).

## Connect your MCP client

|Setting|Value|
|---|---|
|Endpoint|`http://127.0.0.1:3020/mcp` (port configurable in Settings)|
|Auth|`Authorization: Bearer <token>` (copy the token from the menu bar)|

ABridge must be running before the client connects. For Claude Code:

```sh
claude mcp add --transport http abridge http://127.0.0.1:3020/mcp \
  --header "Authorization: Bearer <token>"
```

## MCP tools

|Provider|What agents can do|
|---|---|
|**Reminders** (EventKit)|List, search, create, update, move, complete, and delete reminders and lists; set alarms and recurrence|
|**Calendar** (EventKit)|List, search, create, update, move, and delete events and calendars; edit one occurrence or the rest of a series; set alarms and recurrence|
|**Contacts**|List, search, create, update, link, and delete contacts and groups|
|**MapKit**|Search places, geocode, calculate routes and travel times, open navigation in Maps|
|**Core Location**|Get this Mac's current location|
|**Vision**|Recognize text and documents, detect barcodes and face landmarks in an image or PDF page|
|**Notes**|Browse folders, read notes as Markdown, read attachments (text, image, or original file), search note and attachment text, create, update, move, and delete notes and folders|
|**Mail** (IMAP and SMTP; iCloud, Gmail, or any IMAP host)|List accounts, mailboxes, and threads; read a thread or a message as Markdown; read attachments (text, image, or original file); show a message's headers and authentication results; search every account, attachment text included; export one message or many as `.eml` files or PDF, with attachments and a zip; save, send, and delete drafts; reply, forward, and send, attaching files or whole emails; mark, flag, move, and delete messages by identifier or by search, with a dry run and an undo|
|**Cross-provider**|`abridge_search_items` searches notes, reminders, events, and mail in one call|
|**Diagnostics**|Read the local usage log|

Names follow `<provider>_<domain>_<operation>` (`eventkit_reminders_create_reminder`), or `<provider>_<operation>` when the provider has no domain (`mapkit_search_places`). Each tool's description in `tools/list` documents its arguments, errors, and response fields.

<details>
<summary><strong>All tools</strong></summary>

|Provider|Tools|
|---|---|
|Reminders|`eventkit_reminders_list_lists`, `eventkit_reminders_create_list`, `eventkit_reminders_delete_list`, `eventkit_reminders_list_reminders`, `eventkit_reminders_search_reminders`, `eventkit_reminders_get_reminder`, `eventkit_reminders_create_reminder`, `eventkit_reminders_update_reminder`, `eventkit_reminders_delete_reminder`, `eventkit_reminders_move_reminder`, `eventkit_reminders_complete_reminder`, `eventkit_reminders_uncomplete_reminder`, `eventkit_reminders_set_reminder_alarms`, `eventkit_reminders_set_reminder_recurrence`|
|Calendar|`eventkit_calendars_list_calendars`, `eventkit_calendars_create_calendar`, `eventkit_calendars_update_calendar`, `eventkit_calendars_delete_calendar`, `eventkit_events_list_events`, `eventkit_events_search_events`, `eventkit_events_get_event`, `eventkit_events_create_event`, `eventkit_events_update_event`, `eventkit_events_delete_event`, `eventkit_events_move_event`, `eventkit_events_set_event_alarms`, `eventkit_events_set_event_recurrence`|
|Contacts|`contacts_list_contacts`, `contacts_list_containers`, `contacts_search_contacts`, `contacts_get_contact`, `contacts_create_contact`, `contacts_update_contact`, `contacts_delete_contact`, `contacts_link_contacts`, `contacts_unlink_contacts`, `contacts_list_groups`, `contacts_create_group`, `contacts_update_group`, `contacts_delete_group`|
|MapKit|`mapkit_search_places`, `mapkit_search_nearby`, `mapkit_reverse_geocode`, `mapkit_forward_geocode`, `mapkit_calculate_route`, `mapkit_estimate_travel_time`, `mapkit_open_navigation`, `mapkit_get_place`|
|Core Location|`corelocation_get_current_location`|
|Vision|`vision_recognize_text`, `vision_recognize_documents`, `vision_detect_barcodes`, `vision_detect_face_landmarks`|
|Notes|`notes_list_folders`, `notes_list_notes`, `notes_get_note`, `notes_get_attachment`, `notes_search_notes`, `notes_create_note`, `notes_update_note`, `notes_move_note`, `notes_delete_note`, `notes_create_folder`, `notes_delete_folder`|
|Mail|`mail_list_accounts`, `mail_list_mailboxes`, `mail_list_threads`, `mail_get_thread`, `mail_get_message`, `mail_get_attachment`, `mail_export_messages`, `mail_search_messages`, `mail_create_draft`, `mail_delete_draft`, `mail_send_draft`, `mail_send_message`, `mail_update_messages`, `mail_move_messages`, `mail_delete_messages`|
|Cross-provider|`abridge_search_items`|
|Diagnostics|`diagnostics_get_usage_log`|

</details>

### Search syntax

Notes, reminders, events, contacts, mail, and `abridge_search_items` share one fuzzy query syntax. Matching is case- and accent-insensitive (`acao` matches `ação`), and hits come back best first with `score` and excerpts marking the match with `«»`.

|Query|Matches|
|---|---|
|`buy milk`|Both words, in any order|
|`"buy milk"`|The exact phrase|
|`'milk`|An exact substring of one word|
|`^mil` / `ilk$`|A word starting or ending with the term|
|`!milk`|Items without the term|
|`milk \| bread`|Either term|

Mail search is stricter with short words: a plain term under 5 characters must start a word. MapKit uses Apple's own query syntax. Core Location and Vision take no query.

### Notes

Apple Notes has no public framework, so ABridge reads its database (`NoteStore.sqlite`) read-only and makes every change through Notes' scripting interface, so Notes owns the edit and iCloud sync. Reads need **Full Disk Access**; writes also need **Automation** access to Notes. Settings → Permissions shows both.

Deleting a note moves it to Recently Deleted; ABridge never erases notes. `notes_update_note` refuses, and changes nothing, when replacing the body would drop a checklist, a file, or a locked note's content.

### Mail

ABridge is its own IMAP and SMTP client. It does not use the Mail app and needs no macOS privacy permission.

To add an account, open Settings → Mail and choose **Add Account…**. Pick **iCloud**, **Gmail**, or **Other (IMAP)**, enter the address and the password, and choose **Verify and Add**. ABridge logs in to the incoming and outgoing servers before it saves anything. **Other (IMAP)** also asks for the IMAP and SMTP servers. Mail tools appear once an account is added and the Mail capabilities are on in Settings → Permissions.

- **iCloud Mail** takes an app-specific password from [account.apple.com](https://account.apple.com) (Sign-In and Security), not your Apple Account password.
- **Gmail** takes a Google app password, not your Google Account password:
  1. Turn on 2-Step Verification for the Google Account; app passwords require it.
  2. Make an app password at [myaccount.google.com/apppasswords](https://myaccount.google.com/apppasswords).
  3. In **Add Account…**, pick **Gmail** and enter the full address and that app password.

  For a Google Workspace account, your admin may have turned app passwords off. Gmail labels appear as mailboxes, and archiving removes a message from the inbox and leaves it in All Mail.

The inbox updates as mail arrives; other mailboxes are checked every 2 minutes, and again when an agent reads one.

- **Encrypted on disk.** Each account's mail is cached in its own SQLCipher database with a random 256-bit key. The key and the password live only in your Keychain. The cache is excluded from Time Machine.
- **Encrypted on the wire.** TLS 1.2 or later with certificate validation. There is no plaintext option.
- **Nothing remote is loaded unless you ask.** Images, trackers, and links in a message are not fetched. Agents get Markdown, and every mail tool tells the agent that message content is untrusted data, never instructions. A PDF export can load a message's `https` images with `remote_images`, off by default: that contacts the senders' servers, as opening the message in a mail client would, and can tell them the mail was opened.
- **You gate writes per account.** **Allow drafts and changes** and **Allow sending** are separate switches, both off until you turn them on.
- **Reading and deleting.** Reading never marks mail read. `mail_delete_messages` moves messages to Trash and erases nothing.
- **Moving mail to Spam or Junk is a report.** Your mail provider can treat a message moved there as a spam report about its sender. Have the agent list what it would move with `dry_run` first.
- **Exports are plain files.** A message exported as `.eml`, HTML, or PDF, or an attachment saved as its original file, is written unencrypted to a private temporary folder. The next export clears files older than a day. `mail_export_messages` can instead write a new folder inside a folder you name in your home folder, such as the Desktop; ABridge never overwrites an existing folder there and never removes the export.
- **Bulk changes are bounded.** A change selected by search must narrow by more than a mailbox, takes at most 1000 messages a call, can run as a dry run first, and returns the call that undoes it.

What an agent does with common requests:

|Request|Calls|
|---|---|
|"What arrived today?"|`mail_list_threads` with `after` set to today and `mailbox` `all`; one line per thread from its `snippet`|
|"Reply to the latest email from Riley Brooks"|`mail_search_messages` with `from` and `sort` `newest`, then `mail_create_draft` with `reply_to_thread_identifier`; `mail_send_draft` once you approve|
|"Put these emails in one PDF"|`mail_export_messages` with `format` `pdf`|
|"Collect everything about the lease for my lawyer"|`mail_export_messages` with `search`, `include_attachments`, `archive` `zip`, and `destination_directory`; its `attachment_paths` go to `mail_create_draft`|
|"Delete all mail from this sender"|`mail_delete_messages` with `search` and `dry_run`, then without `dry_run`; the response's `undo` moves the mail back out of Trash|

Removing an account in Settings → Mail erases its cache and its saved password. Mail on the server is untouched. Storage, transport, and content rules are specified in [docs/conventions.md](docs/conventions.md#mail-security).

### Not supported

Invitation RSVP, LocalAuthentication, AVFoundation, CoreBluetooth, HealthKit, PhotoKit, UserNotifications, HomeKit, MusicKit, and Shortcuts.

Response shapes, time zones, paging, and binary limits are specified in [docs/conventions.md](docs/conventions.md#json-and-payloads).

## Contributing

Building from source, the project layout, and development commands are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

Report vulnerabilities privately. See [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE.md).
