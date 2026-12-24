# ABridge — Product Requirements Document

## Overview

ABridge is a native macOS application that exposes Apple platform capabilities and the user's mail accounts through a local, authenticated MCP server.

Its purpose is to act as a generic bridge between external applications and three kinds of source: Apple frameworks, Apple apps without a public framework, and mail accounts reached over IMAP and SMTP.

ABridge contains no application-specific logic. It does not know who is consuming it, why requests are made, or what higher-level workflows exist. It simply exposes native Apple functionality and mail in a secure, modular, and predictable way.

The application is intended to become a reusable platform for these integrations.

---

# Goals

- Expose Apple-native APIs through MCP.
- Expose the user's mail accounts through MCP as agent-readable Markdown, with fast search across accounts.
- Provide a single local endpoint for all integrations.
- Keep Apple framework integration isolated from application logic.
- Make new Apple framework integrations straightforward to add.
- Keep the bridge generic and reusable.
- Minimize Swift code.
- Centralize all non-platform logic in Rust.

---

# Non-goals

ABridge is not:

- a productivity application
- a reminders application
- a calendar application
- a workflow engine
- an automation platform
- an AI agent
- an orchestration engine
- a mail client for people (it has no interface for reading or writing mail)
- a synchronization service between accounts, devices, or apps (the mail cache is a local copy of each account's server)
- a cloud service
- a separate background daemon or launchd service (the MCP server runs inside the menu bar app process)

Business logic belongs to the MCP client, not to ABridge.

---

# Design Principles

The project follows several core principles.

## Generic

ABridge bridges Apple data and mail in the shape agents read, link, and act on, without assuming a client-specific workflow.

It should be equally usable by:

- AI agents
- desktop applications
- automation platforms
- scripts
- future integrations

## Thin wrapper

Swift adapters call Apple frameworks and serialize their objects. Rust shapes the MCP response for agents: compact list/search summaries, useful get/write details, Markdown rich text, ranked local text search, and files as MCP content items. Framework/store internals and empty values stay out of the response.

For Apple apps without a public framework, a provider may read the app's own store read-only and write through its scripting interface. Notes and Messages use this path and follow the same response principles.

The mail provider is a native IMAP and SMTP client in Rust. It keeps an encrypted local cache of each account, turns email into Markdown, and sends every change to the server first. It follows the same response principles.

ABridge contains no business logic beyond write-safety guards; client workflows remain in the MCP client. Rust serializes scripting writes, confirms each specific outcome in the store, and returns `write_unconfirmed` if it does not appear. Notes refuses permanent deletion by checking Recently Deleted live in the script, and prechecks the app's sibling-folder-name rule, returning `folder_name_taken` with the existing folder's identifier. Messages sends one message at a time, never retries, and returns `send_unconfirmed` when a send it handed to Messages does not appear in the store. Mail deletes only to Trash, takes a reply's recipients from the original message, and checks each account's switches for changes and for sending at call time.

## The source of truth stays outside ABridge

ABridge is never the system of record.

Apple frameworks, or the Apple app when it has no public framework, own Apple data. Notes' store is never written directly: Notes performs every mutation through its scripting interface and owns iCloud sync. The Messages database is never written either: Messages performs every send.

Each mail account's server owns its mail. ABridge keeps one encrypted cache per account so that reads and search are fast and cover every account. The cache is a copy: every write goes to the server first, and a cache that cannot be opened is deleted and refilled.

The application stores only:

- configuration, including the non-secret settings of each mail account
- authentication credentials: the API key, and each mail account's password and cache key, all in the Keychain
- operational state
- local usage audit logs (operational metadata only, not Apple framework data or mail)
- the encrypted mail cache, one database per account
- private group-selection records for Messages: group fingerprints and revisions only, never raw IDs, names, handles, or message content
- files an agent exports (messages or attachments): in a private temporary directory that later exports clear after 24 hours, or in a new folder inside a folder the caller names in the user's home
- copies of the files an agent sends through Messages, in Messages' own attachments folder (`~/Library/Messages/Attachments/abridge/`), where they stay after the send

## Modular

Every Apple framework is implemented as an independent provider. An Apple app without a public framework may instead have a Rust-native provider named for the app. Notes and Messages bypass `ProviderBridge` for their own data; Swift only registers them, checks the corresponding data folder and Automation separately, and presents their Permissions cards. Mail is Rust-native too and named for the service; Swift keeps its account list, its Keychain items, and the Mail settings tab.

Adding a provider should not require modifying existing providers.

---

# Architecture

The architecture is defined in:

`docs/architecture-bootstrap-guide.md`

That document is the authoritative architectural specification for this project.

It defines:

- repository layout
- Swift/Rust boundaries
- provider architecture
- server lifecycle
- UniFFI integration
- authentication
- testing
- build system

Coding conventions (naming, libraries, formatting, error handling) are defined in:

`docs/conventions.md`

This document intentionally does not duplicate architectural or coding-convention details.

---

# Provider Scope

ABridge includes EventKit, Contacts, MapKit, Core Location, Vision, Notes, Messages, and Mail. Notes and Messages are the providers for Apple apps without a public framework, and Mail is the only provider that talks to a remote server.

The EventKit objective is to bridge the APIs available on macOS in both domains, with responses shaped for agents:

- Reminders
- Calendar

The bridge should expose Apple functionality rather than implementing custom reminder or calendar behavior.

---

# EventKit Provider

The EventKit provider should expose the capabilities supported by Apple's EventKit framework.

The provider keeps Apple's operations and filtering semantics while returning compact, actionable responses.

## Reminders

Including, but not limited to:

- reminder lists
- reminders
- create
- update
- delete
- complete
- uncomplete
- notes
- due dates
- start dates
- alarms
- recurrence
- priorities
- search
- filtering
- calendar assignment
- move operations

## Calendar

Including, but not limited to:

- calendars
- events
- recurring events
- attendees (where supported)
- locations
- availability
- notes
- URLs
- alarms
- search
- create
- update
- delete

Whenever Apple expands EventKit, the provider should evolve to expose those capabilities while preserving the same architectural principles.

---

# Mail Provider

The mail provider gives agents the user's mail accounts: any number of them, added in Settings with the iCloud or Gmail preset or a custom IMAP and SMTP host.

It is a native IMAP and SMTP client. It does not use the Mail app, and it needs no macOS privacy permission.

## Reading

- accounts, mailboxes, and threads, newest first
- a thread or a message as Markdown, with quoted history and signatures set apart
- attachments as text, as an image, or as the original file
- a message exported as `.eml`, HTML, or PDF
- many messages exported to a folder: `.eml` files or PDF (one combined document or one per message), with their attachments, an index, and a zip
- ranked search across every account, including attachment text

## Writing

- drafts: a new message, a reply, or a forward, saved to the server's Drafts mailbox
- sending a saved draft, or a message at once
- marking read or unread, flagging, and moving, by identifier or for every message a search matches
- deleting, which moves to Trash
- a dry run before a bulk change, and the call that undoes it afterward

## Requirements

- Mail at rest on the server Mac is in an encrypted cache, one database per account, whose key is in the Keychain. Passwords are in the Keychain. A message or an attachment becomes a plain file only when an agent asks for an export.
- Connections to mail servers use TLS with certificate validation. There is no plaintext option.
- Remote content in a message is not fetched. The one exception is opt-in per call: a PDF export may load the message's `https` images.
- Message content is untrusted: every mail tool says so, and it is never treated as instructions.
- A new account starts private. Each agent can have different tools on each account, including separate choices for creating drafts and sending mail.
- Reading never marks mail read.
- Removing an account erases its cache and its Keychain items and leaves the server untouched.

The precise rules are in `docs/conventions.md` § Mail security.

---

# Messages Provider

The Messages provider gives agents the user's conversations in Apple Messages: iMessage, SMS, and RCS.

Messages has no public framework. The provider reads the Messages database on the server Mac read-only and sends through the Messages app's scripting interface, so Messages owns every conversation and performs every send. Reading needs the Messages folder. Opening attachments also needs the Attachments subfolder. Sending also needs Automation access to Messages.

## Reading

- conversations, newest activity first, with participants, unread counts, and the last message
- the messages of one conversation, named by contact, group, phone number, or address, with attachments, tapbacks shown on the message they belong to, replies, edits, unsent messages, delivery status, and group events
- one person's conversations read together when they have several (phone and email, iMessage and SMS)
- filters by date, sender, and attachment kind, with a count of everything that matches
- ranked search of message text across every conversation the agent can use, within one conversation, or from one sender
- attachments as text, as an image, or as the original file, when Messages keeps the file on the server Mac
- contact names beside phone numbers and addresses, when reading Contacts is enabled and the contact is shared with the agent; a response says so when names were not available

## Sending

- text, files, or both, to an existing conversation by name, or to a phone number or an email address over iMessage or SMS, with the delivery status in the answer
- when the agent has selected conversations only, sending stays within those existing conversations and cannot start another

## Requirements

- The Messages database is never written.
- Sending is off until the user turns it on by itself. Giving an agent access to Messages enables reading and search only.
- A send is real and immediate. The send tool tells the agent to show the user the recipient, the text, and the files, and to get approval first.
- Sends run one at a time, are confirmed in the Messages database within a fixed wait, and are never retried. Every send error says whether anything was sent; `send_unconfirmed` means the message may have been sent.
- Message content is untrusted: every Messages tool says so, and it is never treated as instructions.
- Reading never marks a message read.
- A name that fits more than one person or group is never guessed. Any candidates returned are limited to conversations the agent can use.
- An attachment whose file is not on the server Mac is marked in the message that carries it, and a caller can ask for only the messages whose files are here.
- A file an agent sends is copied into Messages' attachments folder so that Messages can read it, and the copy stays there.

## Not available

ABridge uses no private frameworks, so it cannot send a tapback, reply to one specific message, edit or unsend a message, send read receipts, or create a group chat. Sending SMS needs Text Message Forwarding from an iPhone.

The precise rules are in `docs/conventions.md` § Messages security.

---

# Future Providers

The architecture is intentionally provider-based.

Future providers include:

- HealthKit
- PhotoKit

Additional Apple frameworks or Apple apps without a public framework may be added as independent providers.

Each provider should be self-contained and follow the architecture defined in `architecture-bootstrap-guide.md`.

---

# Runtime Model

ABridge is a **menu bar agent** — a single macOS application process that embeds the MCP HTTP server in Rust. There is no separate background service or daemon.

The user has full control over availability:

- **Launch at login** is optional and off by default. When enabled, the app starts at user login via `SMAppService.mainApp`.
- **MCP server state** is independent of launch at login. The server restores whatever the user last chose: if MCP was enabled when the app last ran, it starts enabled on the next launch; if disabled, it stays off.
- Port, enabled capabilities, and other settings persist across launches.

Launch at login only brings the application process up. It does not force the MCP server on unless the user previously left it enabled.

---

# User Interface

The SwiftUI application exists only to configure and monitor the bridge.

Its responsibilities include:

- provider status
- permission status
- mail accounts (add and verify, sync status, per-account switches, change password, remove)
- API key management (masked display, copy, reset)
- localhost port configuration
- launch at login toggle
- MCP server enable/disable
- server status
- diagnostics and usage logs

### Settings navigation

| Section | Purpose |
|-----|---------|
| **Agents** | Add or select an agent. Its **Permissions** tab controls tools, calendars, reminder lists, mail accounts, chats, note folders and contacts. **Access token** connects a local client, **Connections** manages its one remote connection, and **Activity** shows that agent’s requests. |
| **macOS Access** | Review and request access on this Mac. **Experimental features** shows Messages, Notes and remote access settings without granting an agent permission or turning on remote access. |
| **Mail Accounts** | Connect iCloud, Gmail or custom IMAP/SMTP; edit identity, servers and credentials; check sync status; review per-agent access; remove accounts |
| **All Activity** | Recent events across agents, diagnostics, success and failure filters, recording, copy and clear |
| **MCP Server** | Server on/off, pause, port, endpoint, restart and **Allow remote access**, the one switch for all remote connections |
| **General** | Launch at login, icon mode, update preferences and checks, access key storage and About |

The application is not intended to browse, edit, or manage Apple data or mail directly.

### Access to chats, folders and contacts

Messages, Notes and Contacts each offer three choices per agent:

- **None**: no access. This is the default for new access.
- **Selected**: only the exact items the user picks.
- **All**: every item, including future ones. Only the user can choose this; presets and failed loads never do.

| App | With Selected | Requires All |
|-----|---------------|--------------|
| **Messages** | Read, search and, when allowed, send in selected existing chats | Starting a chat |
| **Notes** | Read, search, create and edit notes in selected folders; move notes between them | Creating or deleting folders; deleting notes |
| **Contacts** | List, search, read, edit and delete selected cards | Creating, linking or unlinking contacts; using groups or accounts |

Requirements:

- A change to a group’s members observed by ABridge requires selecting that chat again, even if the original members return and Messages later deletes the event. Renaming it does not. ABridge cannot detect changes reversed and erased before it reads the store.
- Folder selections do not include subfolders. Smart folders cannot be selected. A note’s access follows its current folder.
- Contact selections cover individual cards, not other cards linked to the same person. Unshared contacts are not used to find or name people in Messages.
- An item that is missing or cannot be matched exactly gives no access. Settings marks it unavailable until the user removes or reselects it; ABridge never substitutes a similar item.
- Limits apply to the shared items, not to what people wrote inside them.
- Presets keep existing selections and **Ask** choices for retained actions. They cannot add one of these apps before the user sets it up. Unchecked apps are cleared, except that Contacts, Messages and Notes stay paused with their choices if they were already paused.
- Duplicating an agent copies its selections. Upgrading keeps **All** and **Ask** for agents that already use these apps.
- **Test access** checks a specific current item, or both folders for a move, and reports when an action would **Ask**. It never runs the action.

---

# Networking

ABridge exposes a local authenticated MCP endpoint.

Characteristics:

- localhost only (`127.0.0.1`)
- configurable port (default `3020`)
- bearer token authentication
- no remote access by default; upgrading never turns it on

Remote access is experimental and opt-in:

- Each agent has at most one remote connection: a computer paired through Tailcat, or an OpenAI Tunnel for Dot. A paused connection still counts. The user disconnects it before setting up another.
- Each computer or account needs its own agent and pairing. Grok Bots on one account share a computer, so they share one agent’s permissions. Duplicating an agent copies permissions, never its token or connection.
- **Grok Bot** is its own client in **Add Agent**, separate from the local **Grok CLI**. The user reviews and sends a setup prompt, pastes a one-use invitation into Grok’s masked form and approves the pairing on the Mac, without using a terminal. A new agent starts with no app access.
- **Guide sent** appears after the Mac sends the general guide on this device’s connection. It does not confirm receipt or a live connection. The user checks the result in Grok Bot before choosing permissions and can repeat the test. Upgrading the connector keeps the pairing.
- **Allow remote access** controls both connection types. Turning it off keeps each connection and its paused state, and does not affect local clients.
- The user confirms the intended account and enters the fingerprint shown on the other computer for each Tailcat pairing. ABridge allows approval only when it matches, and never replaces a connection automatically.
- If an agent has several connections from an earlier version, the upgrade keeps its valid Dot tunnel, or otherwise the first paired device, and removes the rest.

The mail provider also connects out, to the IMAP and SMTP servers of each configured account, over TLS with certificate validation. Those connections do not make the MCP endpoint reachable from the network.

Networking behavior is defined by the architecture guide.

---

# Authentication

Each agent has its own **API key**, transmitted as a Bearer token:

```
Authorization: Bearer <key>
```

### API key (V1)

| Aspect | Requirement |
|--------|-------------|
| Generation | Cryptographically random (256-bit entropy) |
| Format | Prefixed identifier, e.g. `ab_live_<random>` |
| Storage | macOS Keychain (Swift); Rust receives at runtime only |
| UI | Masked by default (e.g. `ab_live_••••••••3f9a`); Copy reveals full key |
| Rotation | User-initiated reset; the new key applies live, without a server restart. Endpoint or transport changes may still rebuild the server |
| Logging | Bearer tokens and API keys must never appear in logs |

`/health` does not require authentication. All MCP routes require a valid Bearer token. A client whose setup command cannot send a header may put the key in the address instead, as the last path segment: `POST /mcp/<key>`.

### Agent authorization

- The token identifies the agent. Each request can use only that agent’s tools and items, with the same limits for local and remote connections.
- macOS Access, Experimental features, tool permissions and **Ask** remain separate requirements. Sharing an item bypasses none of them.
- Requests for unshared and missing items are refused without revealing which it was.
- Narrowing or removing access applies to new requests and those waiting for approval. It cannot undo an action already running.
- A tool cannot be given the path to an app’s private data files to get around these limits.

### Mail account credentials

| Aspect | Requirement |
|--------|-------------|
| Password | An app-specific password for iCloud, an app password for Gmail; for another host, the password its IMAP and SMTP servers accept |
| Storage | macOS Keychain (Swift), one item per account; Rust receives it at runtime only |
| Verification | An account, or a new password, is saved only after an IMAP login and an SMTP authentication succeed |
| Cache key | Random 256-bit key per account, in the Keychain only |
| Logging | Passwords and cache keys must never appear in logs, errors, or MCP responses |

### Future authentication

Version 1 ships Bearer-only. Future versions may add:

- mutual TLS
- Unix domain socket transport with peer credentials
- request signing (HMAC)

These are not in Version 1 scope. The PRD will be updated when a specific alternative is chosen.

---

# Diagnostics and Usage Logging

ABridge records **local, operational usage metadata** to help users and MCP clients understand bridge activity. This is not Apple framework data and does not include request or response payloads.

### Recorded events (when logging is enabled)

| Field | Recorded |
|-------|----------|
| Timestamp (UTC) | Yes |
| MCP tool name | Yes |
| Success or failure | Yes |
| Duration (ms) | Yes |
| Request/response payloads | No |
| Bearer tokens | Never |
| Mail passwords, cache keys, message content | Never |

Lifecycle events are also captured: server start/stop, port bind, MCP client `initialize`, and API key rotation (event only — not the key value).

### User control

- **Record activity** in Activity (default: on). Agent verification works independently and retains only a recognized agent category or an unknown label, time and connection sequence for the running server.
- When off, new events are not recorded. Existing buffer remains readable until cleared or rotated out.
- Logs are local only — no cloud sync or remote telemetry.

### Storage

- The MCP diagnostics log holds up to 1,000 events in memory. Activity keeps the latest 100 across server restarts until cleared or the app quits. Clearing history clears both.

### MCP diagnostics tool

A read-only MCP tool (`diagnostics_get_usage_log`) returns the accumulated audit log as JSON. It requires normal Bearer authentication. When logging is disabled, the tool still responds but indicates that recording is off and returns only previously captured entries (if any).

---

# Data Ownership

ABridge stores only:

- application configuration, including non-secret mail account settings
- authentication credentials (Keychain)
- operational state
- local usage audit logs (metadata only)
- the mail cache: one encrypted database per account
- private group-selection records for Messages: group fingerprints and revisions only, never raw IDs, names, handles, or message content

Apple data remains owned by Apple frameworks or, for providers without a public framework, the Apple app. Mail remains owned by each account's server.

The mail cache is the only application database. It exists so that reads and search are fast and cover every account, and the server can refill it at any time. No other provider should introduce a database unless it explicitly requires one. Read-only access to an Apple app's store and an in-memory search index do not transfer data ownership to ABridge.

---

# Success Criteria

ABridge is successful when:

- it exposes Apple frameworks, Notes, Messages, and mail accounts through a stable local MCP endpoint
- Swift remains limited to UI and Apple platform integration
- Rust owns all application behavior
- providers remain completely independent
- Apple frameworks, apps without a public framework, and mail servers remain the system of record
- new providers can be added without architectural changes
- the bridge stays independent of client-specific workflows
- Apple data and mail are exposed in the shape agents read, link, and act on
- users control launch-at-login and MCP server state independently
- usage can be inspected locally and via a read-only MCP diagnostics tool
- API keys are strong, masked in the UI, and never logged
- mail is on disk only encrypted, apart from files an agent asked for and short-lived scratch files, and mail passwords and cache keys are stored only in the Keychain