# AGENTS.md — rust/

Scoped rules for the Rust workspace: `abridge_core` (the UniFFI library) and the mail crates it links, `abridge_mail_content`, `abridge_mail_net`, and `abridge_mail_store`. Root `AGENTS.md` still applies.

## Required skills

When **rust-best-practices** is installed, read it before writing or reviewing Rust in this directory.

## Overrides (mandatory)

These supersede **rust-best-practices** when that skill is installed, and they supersede generic Rust advice. `docs/conventions.md` is canonical when this file and the skill disagree.

### Errors

- Use **`thiserror` only** — do not add `anyhow` (this crate is a `staticlib` exposed via UniFFI, not a standalone binary).
- Expose errors as **`CoreError`** with `#[derive(uniffi::Error)]`.
- Return `Result<T, CoreError>` on all user-input and external-data paths.
- Exception: Rust-native providers may return provider-local typed errors inside Rust, without UniFFI error exports: `NotesError`, `MessagesError`, and for mail `MailError` over the mail crates' `StoreError`, `MailNetError`, `ContentError`, and `ComposeError`. Each mail error carries a stable snake_case code and never a credential, key, or message content. A `MessagesError` is a stable snake_case code and a message that never quotes message content; `chat_name_ambiguous` adds `candidates`, the chats the name could mean.
- Never `unwrap()` / `expect()` on UniFFI-reachable paths — panics abort the app.

### UniFFI

- Proc-macro mode only — no UDL files.
- Re-export the public FFI surface from `lib.rs`.
- `ProviderBridge: Send + Sync` via `#[uniffi::export(callback_interface)]`.
- Follow `docs/conventions.md` for Record/Enum/Object attributes.
- Treat `lib.rs` exports as a stable cross-language contract; prefer additive changes and review removals or signature changes as FFI/API breaks.
- Keep the FFI surface small and explicit; do not expose Rust-internal abstractions or clever type machinery across UniFFI boundaries.
- Prefer owned values at FFI edges and async/callback boundaries; do not rely on borrowed data surviving across Swift callbacks or spawned tasks.

### Dependencies

- Use only crates listed in `docs/conventions.md`.
- Do not add `anyhow`, `cargo-insta`, or alternative HTTP/MCP crates without an architecture change.
- Prefer narrow dependencies and stable crate boundaries over convenience crates that increase API or runtime surface area.
- Do not introduce abstractions that assume `abridge_core` is a standalone backend service; embedded HTTP remains host-app controlled.
- The mail crates stay UniFFI-free and one-directional: `abridge_core` depends on them, they do not depend on it or on each other. `abridge_mail_content` does no I/O, `abridge_mail_net` no storage or MIME parsing, `abridge_mail_store` no network.

### Testing

- `#[cfg(test)]` modules and `tests/` integration tests only — no snapshot testing (`insta`).
- Primary test seam for bridge-backed calls: **`MockProviderBridge`** implementing `ProviderBridge`. Rust-native providers bypass it. Notes uses SQLite fixture stores and attachment files in temporary directories (`notes/fixture.rs`, `notes/attachment_fixture.rs`). `notes_get_attachment` Vision tests mock `ProviderBridge` for that call. Never use the real Notes store or `osascript`; only the macOS-only rendition test may run `sips` on a fixture image.
- Messages tests use SQLite fixture stores built from `messages/fixture_schema.sql` in a temporary home (`messages/fixture.rs`), with attachment files beside them, and replace the script runner on the test thread (`set_runner_for_test` in `messages/osascript.rs`; `send::set_test_budget` shortens the confirmation and status waits, and `store::fail_snapshots_after` makes later snapshots fail as a locked store). Contact-name tests mock `ProviderBridge` for the `list_contacts` call. Never open the real `chat.db`, start `osascript`, or send a message. Fixture people are made up (`Jordan Park`, `+1 555` numbers).
- Mail tests run against fakes: `abridge_mail_net` scripts IMAP and SMTP over an in-memory stream (the session is generic over its stream, so tests need no TLS), `abridge_mail_store` opens encrypted stores in temporary directories, and `abridge_core` uses the in-process `mail/fake/` server. Integration tests in `tests/` route one mail data directory to it with `abridge_core::test_sync::mail::FakeMailServer` (`test-sync` feature; `unroute_mail_dir` afterward). Never connect to a real mail server or read the Keychain. Fixture people are made up (`Jordan Park <jpark@example.com>`, `Riley Brooks <rbrooks@example.com>`). Assert that no response, status, or audit entry contains the password or database key.
- Cover `agent_shape` summary/detail consistency, omission, meaningful false outcomes, request rewrites, and binary content separation with framework JSON fixtures and the bridge seam. Cover shared `fuzzy` ranking/query semantics and Notes Markdown, filtering, and cache invalidation with fixture data. Cover Messages tapback folding, `attributedBody` decoding, search-cache invalidation, and every send outcome the same way.
- Test names: short and descriptive (`rejects_empty_token`) — not long Apollo-style sentences.
- Prefer seam-level tests for routing, auth, lifecycle, and callback behavior over end-to-end runtime coupling.
- Add focused tests for boundary behavior: error translation, callback ordering, graceful shutdown, and task cancellation where applicable.
- Run `TZ=UTC just test-rust` and `just lint-rust` before claiming done.
- Release builds (`just build-rust` / `build-macos.sh`) must **not** pass `--features test-sync`.

### Agent-facing responses and search

- `agent_shape/` owns client-facing shapes for bridge-backed providers and diagnostics; Swift keeps serializing framework objects. `mcp/mod.rs` applies shaping before delivery. Its `prepare` step may rewrite requests before dispatch, including listing contacts for fuzzy ranking.
- Notes shapes live in `notes/shape.rs`, Markdown rendering in `notes/markdown.rs`. Keep `notes/project.rs` internal to write confirmation.
- Mail shapes live in `mail/tools/shape.rs` and `mail/tools/attachment_shape.rs`; `abridge_mail_content` turns email into Markdown. Mail tool definitions and schemas live in `tools/mail.rs`, every schema with `additionalProperties: false`. `tools::accepts_loose_arguments` is true for provider `mail` only: `typed_args::prepare_tool_arguments` coerces string numbers, booleans, and lists before schema validation.
- Messages shapes live in `messages/shape.rs`: one chat summary, one chat header, and one message shape, shared by every messages tool. List and search responses are objects that `query::page_fields` completes with `total`, `next_offset`, and `names_note`. `query::resolve_chat` turns a call's `chat_name` or `chat_identifier` into chats for reads, search, and sends with **All** chats. A send with **Selected** chats resolves in `send::selected_chat`, which requires exactly one eligible chat and uses `resolve_chat` only for `chat_identifier`. Tool definitions and schemas live in `tools/messages.rs`, every schema with `additionalProperties: false`; messages arguments stay strict.
- Reuse `crate::fuzzy` (`fuzzy.rs`, `nucleo-matcher`) for local text search, including Notes, Messages, and contacts/events/reminders queries, and for re-ranking the FTS5 candidates of `mail_search_messages`. Terms match inside a word, case-insensitive and accent-insensitive. A double-quoted segment is one exact phrase; a leading `'` does not quote spaces. Mail tightens the query first (`mail/tools/search_rank.rs`): a plain term under 5 characters must start a word. Keep Apple's date/calendar/completion predicates; MapKit, Core Location, and Vision do not use fuzzy queries.
- Follow root `AGENTS.md` § Agent-shaped responses and `docs/conventions.md` for summary/detail shapes, omission, match evidence, binary content, and renditions.
- `mcp/instructions.rs` builds the `initialize` instructions from the listed tools. A sentence is a `Part` with the tools it names, and it appears only when all of them are listed. Add a `Part` for a new workflow hint; never write a sentence that names a tool the server may not list. The opening and `serverInfo.description` list what is on from the Settings catalog (`capabilities::settings_capability_catalog`) by section: a new Settings group adds its title to `SECTIONS`. Agents may reach the server from another machine: write "the server Mac" in descriptions, instructions, and errors, never "this Mac".

### Rust-native providers

- Two kinds of provider bypass `ProviderBridge` for their own data: a provider for an Apple app without a public framework (Notes and Messages), and a provider that speaks a network protocol (Mail). Framework-backed providers keep their Swift adapters. `notes_get_attachment`, `messages_get_attachment`, and `mail_get_attachment` markdown may call the Vision provider through `ProviderBridge` when `text_source` is `vision`, when `page` is set (that implies vision), or when nothing can be read from the file and that provider is enabled. All three share `attachment/` (MIME sniffing, document text, paging, the Vision rules, exports). Messages also asks the Contacts provider for names through `ProviderBridge` (`list_contacts`), only when `messages::contact_names_allowed` says `contacts.read` is enabled.
- Notes and Messages may perform blocking read-only SQLite and attachment-file I/O in Rust. Use `SQLITE_OPEN_READ_ONLY` and one read transaction per snapshot; never mutate the real store.
- Notes and Messages run their fixed JXA through the shared runner in `osascript.rs` (`run_jxa`: `/usr/bin/osascript -l JavaScript -e <script>` with a timeout, the child killed at the deadline). Each provider keeps its script and timeout in its own `osascript.rs` and maps `RunError` to its own error codes; do not add a second way to start `osascript`. Rust may also spawn `/usr/bin/sips` for image renditions, with a timeout. Pass user input only as JSON on the script's stdin (`osascript -e` holds the fixed script; the payload is not an argument). Keep blocking provider work off Tokio's async workers.
- Rust owns serialized writes, outcome polling, the Notes write-safety guards, and the Messages send rules in root `AGENTS.md`. Agent-facing shapes, renditions, size limits, and approved crates follow `docs/conventions.md`.
- Messages: `messages/send.rs` holds one process-wide lock for a whole send, reads the newest message ROWID as the baseline before the script runs, copies each file into its own new folder under `~/Library/Messages/Attachments/abridge/`, and confirms by polling for the new outgoing rows. Once the rows are there it waits for Messages to mark them (`SETTLE_BUDGET`, 3 seconds; `DELIVERY_BUDGET`, 8 seconds, when the rows are iMessage) and returns each with its `status`. A script that times out still runs the confirmation, so rows that appeared are a success. The copies of a send that reached the script stay, because Messages reads them after the script returns; a staging failure removes the copies that call made. Never retry a send, and never report success without those rows. Every error on the send path says whether anything was sent: `before_send` marks an error before the script as nothing sent, and `after_dispatch` turns a store error during confirmation into `send_unconfirmed`. Keep that true for any new error. `messages/search.rs` keeps one in-memory index per store path and rebuilds it when `chat.db` or its `-wal` sibling changes size or modification time.
- Messages: `send::confirm` ends every phase at its deadline, whatever the reads do. A snapshot that fails with `messages_error` is retried at the next `CONFIRM_STEP`; before every part has a row, `CONFIRM_BUDGET` running out is `send_unconfirmed`; after that, the settle deadline returns the last good shaped read, or `send_unconfirmed` when there is none. Keep any new wait bounded the same way.
- Messages: attachment availability is `attachment::resolve_file` and nothing else (a regular file inside `<home>/Library/Messages/Attachments`, with no symlink or additional hard link). `rows::attachments_for` sets `available` from it for the `file_unavailable` flag, `rows::available_attachment_kinds` uses it for the `file_available` filter, and `messages_get_attachment` reads through it. Do not add a `transfer_state` test.
- Mail runs one supervised sync task per account on the server runtime, each awaited at shutdown. Store calls and content parsing block: run them through `spawn_blocking`, never on an async worker. Tool calls use the account's own on-demand IMAP session, so they never wait behind `IDLE`. A body backlog fetches in batches over at most `BODY_CONNECTIONS` (3) connections, the sync session included; on a `throttled` answer, drop the extra connections for the rest of the pass.
- Mail writes go to the server first, then update the cache from the server's answer (the UIDs and flags it reported). Check `require_write` / `require_send` before any fetch or network call.
- Branch on `MailAccount::is_gmail()` (`X-GM-EXT-1`), never on a host name. On Gmail, take identity and thread from `X-GM-MSGID` and `X-GM-THRID`, treat labels as locations of one message, never append a Sent copy, and drop a message's other locations when it moves to Trash or Spam.
- Wrap a mail secret the moment it arrives (`MailSecret`, `Credentials`, `DatabaseKey`: zeroizing, redacting `Debug`). A new type that holds one needs the same. Keep cached mail inside the encrypted store: no plaintext sidecar, and parsing and conversion work in memory. Plaintext files exist in three places only: exports through `attachment/export.rs`, the new folder `mail/tools/export_dest.rs` creates for `mail_export_messages`, and the `ScratchDir` `sips` reads for an image rendition, removed when the rendition ends.
- Treat mail as hostile input: keep parsing, conversion, and fetches inside `abridge_mail_content::Limits` and the sync size caps, read with `BODY.PEEK`, and never fetch a URL found in a message from Rust. `remote_images` only passes `allow_remote_images` to the `webkit` provider and switches the page to `EXPORT_CSP_REMOTE_IMAGES`; keep it `https` images only and default false. Security model: `docs/conventions.md` § Mail security.

### Patterns (optional, not required)

- **Type state** — optional for `ServerHandle`; the architecture guide's explicit lifecycle state machine is sufficient.
- **`#![deny(missing_docs)]`** — do not enable workspace-wide; document public UniFFI surface only when helpful.

### Public API design

- Favor explicit, stable public APIs over internal cleverness.
- FFI-visible structs, enums, and method signatures should model durable concepts, not incidental implementation details.
- Adding or changing FFI-visible fields, enum variants, error variants, or callback methods is an API review point, not a casual refactor.

### Panic and callback safety

- Any panic on a UniFFI-reachable path or callback-reachable path is a correctness bug; panics can abort the host app.
- Convert recoverable boundary failures into typed `CoreError` variants instead of crashing.
- Never hold locks while invoking Swift callbacks.
- Be conservative with spawned tasks, shared handles, and trait objects: reason explicitly about `Send + Sync`, ownership transfer, and shutdown behavior.

### Logging

- `tracing` only — no `log` crate. Disable ANSI in FFI contexts.
- Log mail events by error code and counts. Never log a password, a database key, an address list, or message content. The same holds for Messages: never log message text, a handle, or a contact name.
