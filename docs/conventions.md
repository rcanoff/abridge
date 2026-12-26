# ABridge — Development Conventions

Coding standards for this project: naming, libraries, formatting, error handling, concurrency, and testing.

For product scope, see `docs/prd.md`. For architecture and bootstrap steps, see `docs/architecture-bootstrap-guide.md`.

---

## Toolchain

| Tool | Version / setting |
|------|-------------------|
| macOS deployment target | 26.0+ |
| Xcode | 26+ |
| Swift | 6.0+ (`project.yml` sets `SWIFT_VERSION: "6.0"`), strict concurrency (`SWIFT_STRICT_CONCURRENCY: complete`) |
| Rust edition | 2024 |
| Rust MSRV | 1.100.1 (stable) |
| Task runner | `just` |
| Project generation | `xcodegen` (`project.yml`) |

Rust targets: `aarch64-apple-darwin` (arm64 only).

---

## Approved libraries

Pin these versions unless a PR explicitly upgrades them.

### Rust (`abridge_core`)

| Crate | Version | Purpose |
|-------|---------|---------|
| `uniffi` | 0.31 | Swift ↔ Rust FFI (proc-macro mode only; no UDL) |
| `thiserror` | 2 | Typed error enums |
| `serde` | 1 | Serialization |
| `serde_json` | 1 | JSON encode/decode |
| `tokio` | 1 | Async runtime (`rt-multi-thread`, `macros`, `sync`, `net`, `time`, `io-util`) |
| `axum` | 0.8 | HTTP server |
| `http` | 1 | HTTP types |
| `tracing` | 0.1 | Structured logging |
| `tracing-subscriber` | 0.3 | Log filtering (`env-filter`) |
| `rusqlite` | 0.40.2 | Read the Notes and Messages SQLite stores read-only and hold the mail cache (`bundled-sqlcipher`: SQLite with SQLCipher compiled in; no system lib in the Xcode link) |
| `flate2` | 1.1 | Gzip and zlib inflation for note bodies and tables (pure-Rust backend) |
| `prost` | 0.14 | Hand-written protobuf messages for note text and embedded tables (no protoc) |
| `base64` | 0.23 | Encode/decode attachment and contact-photo bytes for MCP content items |
| `nucleo-matcher` | 0.3 | Word-level fuzzy query syntax (case-insensitive, accent-insensitive) |
| `jiff` | 0.2 | Civil time, RFC 3339, and the system time zone database (POSIX rules after the last TZif transition) |
| `anydoc` | 0.2 | Document files to Markdown (PDF, Word, PowerPoint, Excel, OpenDocument, RTF, EPUB, CSV; pure Rust, no network) |
| `lopdf` | 0.45.0 | Recover literal word spacing for letter-spaced PDF Markdown (same version used by `anydoc`) |
| `pulldown-cmark` | 0.13.4 | Markdown parser for Notes create/update bodies (default features off) |
| `zeroize` | 1.9.2 | Wipe credentials and remote host keys on drop |
| `tailcat-rust` | 0.2 | Authenticated streams for opt-in Remote Access |
| `getrandom`, `hex` | 0.4, 0.4 | OS-generated host credentials and public device identifiers |

`abridge-remote` owns bounded line framing shared with the `abridge-connect` stdio client. Its CLI-only dependencies include `rpassword` (hidden terminal input) and `rustix` (private credential files). The connector does not link the app, UniFFI or the mail crates.

### Rust (mail crates)

`abridge_mail_content`, `abridge_mail_net`, and `abridge_mail_store` are workspace members that `abridge_core` links. Besides crates from the table above (`thiserror`, `tracing`, `tokio`, `base64`, `zeroize`), they use:

| Crate | Version | Used by | Purpose |
|-------|---------|---------|---------|
| `mail-parser` | 0.11.9 | content | MIME parsing and charset decoding (`full_encoding`) |
| `mail-builder` | 2.0.1 | content | Outgoing MIME (default features off) |
| `scraper` | 0.29.0 | content | HTML DOM for email to Markdown (default features off) |
| `ego-tree` | 0.11.1 | content | Tree walk over that DOM |
| `ammonia` | 4.2.5 | content | HTML sanitizing for the exported page |
| `pulldown-cmark` | 0.13.6 | content | Markdown to HTML for outgoing mail (`html`) |
| `imap-proto` | 0.17.0 | net | IMAP response parsing |
| `mail-send` | 0.7.0 | net | SMTP client (default features off; `abridge_mail_net` hands it the secured stream) |
| `smtp-proto` | 0.2.5 | net | SMTP replies and extensions |
| `rustls` | 0.23.37 | net | TLS 1.2 and 1.3 (`std`, `ring`, `tls12`; default features off) |
| `tokio-rustls` | 0.26.6 | net | TLS streams on Tokio (`ring`, `tls12`) |
| `rustls-platform-verifier` | 0.7.1 | net | Certificate validation against the system trust store |
| `rusqlite` | 0.40.2 | store | The encrypted cache (`bundled-sqlcipher`, `cache`) |
| `sha2` | 0.11.1 | store, core | Identity hash for a message without a `Message-ID`; bind reviewed content to the approved action |
| `xattr` | 1.7.0 | store | Time Machine exclusion attribute (macOS targets only) |
| `tempfile` | 3.27.0 | store, core | Temporary directories in tests (dev-dependency) |

Release profile: `lto = true`, `codegen-units = 1`, `opt-level = "z"`, `strip = true`.

Do not add alternative HTTP or MCP transport crates without an architecture change. MCP is served over the embedded axum server defined in the architecture guide.

### Swift

| Framework | Purpose |
|-----------|---------|
| SwiftUI | UI |
| Observation (`@Observable`) | UI state |
| Swift Testing (`import Testing`) | Unit tests |
| Security | Keychain (bearer token, mail passwords, mail database keys) |
| Foundation | Core types |
| Apple frameworks | Provider adapters only (EventKit, MapKit, etc.) |
| WebKit | Offscreen PDF print of a mail export (`webkit` bridge provider) |
| CryptoKit | In-memory HMAC fingerprint of the mail secrets a server was started with |
| Sparkle 2.10.0 (SPM, exact pin) | App updates: `SparkleUpdaterService` owns the updater; feed and EdDSA public key live in `ABridge/Info.plist` |

No other third-party Swift dependencies unless a PR justifies them.

---

## Naming

### Rust

| Item | Convention | Example |
|------|------------|---------|
| Crate | `snake_case` | `abridge_core`, `abridge_mail_store` |
| Module files | `snake_case.rs` | `providers.rs`, `error.rs` |
| Types (structs, enums, traits) | `PascalCase` | `ServerConfig`, `CoreError`, `ProviderBridge` |
| Functions | `snake_case` | `create_server`, `init_logging` |
| Constants | `SCREAMING_SNAKE_CASE` | — |
| JSON / config fields | `snake_case` | `payload_json`, `bearer_token` |

Keep modules focused; split when a file grows past ~150 lines.

### Swift

| Item | Convention | Example |
|------|------------|---------|
| Types | `PascalCase` | `AppStore`, `ServerService` |
| Properties and methods | `camelCase` | `permissionStatus`, `refreshStatus()` |
| Protocol seams (testability) | `PascalCase` + role suffix | `RemindersPermissionChecking`, `URLOpening` |
| Platform wrappers | `PascalCase` + `Service` | `RemindersPermissionService`, `KeychainService` |
| Provider types | `PascalCase` + `Provider` | `EventKitProvider` |
| Generated UniFFI bindings | Follow generated names | `payloadJson` (camelCase from UniFFI) |

Do not rename generated binding symbols. Wrap them in hand-written `Services/` types instead.

### Providers and operations

Rust routes by `provider` + `operation` string pairs. Framework-backed providers dispatch on the same values in Swift. Three providers dispatch entirely in Rust, bypassing `ProviderBridge` for their own data: `notes` and `messages`, for Apple apps without a public framework, and `mail`, which speaks IMAP and SMTP. One Swift bridge provider serves Rust instead of an MCP tool: `webkit`. It has no capability and no tool; mail's PDF exports call it. `render_pdf` takes `{"html", "allow_remote_images"?, "output_path"?}`, where `html` is a self-contained page of at most 64 MiB (Rust sends at most 48 MiB). It returns `{"pdf_data": "<base64>", "page_count"}`, or with `output_path` writes the file and returns `{"file_path", "page_count", "file_size"}`. Its timeout is 30 seconds plus 5 seconds per MiB of HTML, at most 5 minutes. `merge_pdfs` takes `{"pdf_paths", "output_path"}` (at most 1000 absolute paths) and returns `{"file_path", "page_count", "file_size"}`. `output_path` is an absolute path in an existing folder; the file is created exclusively with mode 0600, and an existing file is `output_exists`. The other error codes are `invalid_arguments`, `render_failed`, `render_timeout`, and `merge_failed`.

| Item | Convention | Example |
|------|------------|---------|
| Provider ID | lowercase Apple framework name; the app name when no public framework exists; the service name for a network protocol | `"eventkit"`, `"mapkit"`, `"corelocation"`, `"notes"`, `"messages"`, `"mail"` |
| Operation | `snake_case` | `"list_calendars"`, `"create_event"`, `"request_access"` |
| Error codes (JSON) | `snake_case` | `"unknown_provider"`, `"unknown_operation"` |
| MCP tool name | `<provider>_<domain>_<operation>`, or `<provider>_<operation>` without a domain; rules in `AGENTS.md` § MCP tool names | `eventkit_reminders_list_lists`, `corelocation_get_current_location` |

The `provider` / `operation` pair is the internal dispatch contract, and each MCP tool name is built from it, so the external surface adds no second vocabulary. Use the same prefix for capabilities: `notes_list_notes` belongs to `notes.read`.
A tool that searches more than one provider uses provider `abridge` (`abridge_search_items`). It has no capability of its own: it is listed when any of `notes.search`, `eventkit.reminders.search`, `eventkit.events.search`, `mail.search`, or `messages.search` is enabled, and it searches only those stores.
The mail capabilities are `mail.read`, `mail.search`, `mail.draft`, `mail.send`, `mail.edit`, and `mail.delete`. Mail tools are listed only while at least one account is configured; a call without one returns `mail_not_configured`.
The messages capabilities are `messages.read` (`messages_list_chats`, `messages_list_messages`, `messages_get_attachment`), `messages.search` (`messages_search_messages`), and `messages.send` (`messages_send_message`).

Config field validation rules (host, port, provider names, bearer token, mail accounts): see `docs/architecture-bootstrap-guide.md` §5 validation matrix.

### Files and generated output

| Path | Edit? |
|------|-------|
| `rust/abridge_core/src/` | Yes — source of truth |
| `rust/abridge_mail_content/src/`, `rust/abridge_mail_net/src/`, `rust/abridge_mail_store/src/` | Yes (the mail crates) |
| `ABridgeCore/` | Never — regenerated by `just build-rust` (PR 2+) |
| `ABridge/Services/abridge_core.swift` | Never — copied from build output |
| `ABridge/Services/*Service.swift` | Yes — hand-written wrappers |
| `ABridge/Providers/` | Yes — thin Apple adapters |

---

## Formatting and lint

### Rust

Requires `rust/Cargo.toml` (PR 2+). Until the workspace lands, skip this section.

`rust/rustfmt.toml`:

```toml
max_width = 120
tab_spaces = 2
```

Run before commit (PR 2+):

```sh
just lint-rust    # cargo clippy -- -D warnings
just test-rust    # TZ=UTC cargo test
```

### Swift

- Config: `.swiftformat`, `.swiftlint.yml` at repo root
- Exclude generated: `ABridge/Services/abridge_core.swift`, `ABridgeCore/`
- Enable strict concurrency in `project.yml`.
- Run before commit:

```sh
just fmt-check-swift
just lint-swift
just test-swift
```

---

## CI

| Workflow | Runner | Path filter |
|----------|--------|-------------|
| Rust CI | Mac mini or `macos-26`; Linux for the connector | `rust/**`, `justfile`, `scripts/ci/**`, `.github/workflows/ci-rust.yml` (macOS because SQLCipher links CommonCrypto and the mail store sets macOS backup attributes) |
| macOS CI | Mac mini or `xcode-27` | `ABridge/**`, `ABridgeTests/**`, `project.yml`, `rust/**` |
| Release | `macos-26` | `vX.Y.Z` tags; runs `just release-build` (see README § Releasing) |

Trusted Apple Silicon builds run in a fresh VM on the Mac mini. The Ubuntu step waits for the build; it does not compile the Mac target. Forks and other contributors use GitHub-hosted Macs. If the PR merge commit changes while waiting, update the branch to start a new check.

Local parity: `just ci`. Pre-push runs a fast subset (skips `build-rust`); install via `git config core.hooksPath .githooks`.

---

## UniFFI rules

- Proc-macro mode only. No UDL files.
- Re-export the public FFI surface from `lib.rs`.
- Use `#[derive(uniffi::Record)]` for structs passed by value.
- Use `#[derive(uniffi::Enum)]` for simple enums.
- Use `#[derive(uniffi::Error)]` + `thiserror` for FFI-exposed errors.
- Use `#[derive(uniffi::Object)]` for stateful handles (`ServerHandle`).
- Use `#[uniffi::export(callback_interface)]` for Swift-implemented traits (`ProviderBridge`).
- Use `uniffi::custom_type!` for a newtype that crosses as a builtin (`MailSecret` crosses as `String`).
- Never `unwrap()` or `expect()` on paths reachable from UniFFI. Panics abort the app.

Changing the FFI API (PR 2+, requires `rust/Cargo.toml`):

1. Edit Rust types in `abridge_core`
2. `just lint-rust && just test-rust`
3. `just build-rust`
4. Fix Swift call sites in hand-written services
5. Never patch `abridge_core.swift` manually

---

## Error handling

### Rust

When using the **rust-best-practices** skill, these project rules override it:

- **`thiserror` only** — no `anyhow` (library crate behind UniFFI, not a CLI binary).
- No `cargo-insta` or snapshot tests; use the seams in § Testing: `MockProviderBridge` for bridge-backed calls, fixture stores/files for Notes and Messages (with a fake script runner for sends), and the IMAP/SMTP fake for mail.
- No workspace-wide `#![deny(missing_docs)]`.
- Type state pattern is optional; prefer the architecture guide's `ServerHandle` lifecycle.

- Return `Result<T, CoreError>` on all user-input and external-data paths. Rust-native providers may instead return provider-local typed errors inside Rust, without UniFFI error exports: `NotesError`, `MessagesError`, and for mail `MailError` over the mail crates' `StoreError`, `MailNetError`, `ContentError`, and `ComposeError`.
- Classify errors precisely; avoid generic catch-all buckets when a specific variant exists.
- Validate config, auth, provider names, and operations in Rust — not in Swift providers.
- Log auth failures and server lifecycle events; never log bearer tokens, mail passwords, mail database keys, or message content.

### Swift

- Translate generated `CoreError` into app-level errors in one place (e.g. `AppError` or the relevant store).
- User-visible errors: human-readable string, red styling, `.textSelection(.enabled)`.
- Never crash on permission, Keychain, or server startup paths.
- Never silently swallow errors.

### Provider errors

Bridge-backed providers return structured JSON via `ProviderResponse`:

```json
{ "code": "unknown_operation" }
```

Set `ok: false` and populate `error_json`. Do not panic or return unstructured strings.

Rust-native providers report errors directly to the Rust MCP layer. Notes, Messages, and mail return structured error JSON in one text item with `isError: true`, without `ProviderResponse`. A mail error is `{"code", "message"}`: a stable snake_case code, and a message that says what to pass instead and whether anything was changed or sent. A read that covers several accounts reports an account that failed in `account_errors` and still returns the others. A messages error is the same `{"code", "message"}` pair, with `candidates` added on `chat_name_ambiguous`: its message never quotes message content, and every error on the send path says whether anything was sent (§ Messages security).

---

## Concurrency

### Swift

- UI stores: `@Observable` + `@MainActor`.
- Inject dependencies via protocols for testability.
- Wrap blocking UniFFI calls with `@concurrent` when they must not run on the main actor.
- Avoid `Task.detached` unless there is a concrete isolation reason.

### Rust

- The embedded server owns its Tokio runtime explicitly.
- `start()` fails cleanly if the port cannot be bound.
- `stop()` performs graceful shutdown with explicit signaling.
- Prefer stop-and-recreate over hot-mutating a live server handle.
- Mail sync is one supervised task per account on that runtime. `stop()` stops the HTTP task, signals the sync tasks, waits up to 5 seconds for each before aborting it, logs out the on-demand sessions, and closes the caches. An account uses at most 4 IMAP connections: up to 3 fetch bodies during a backlog, the sync session included, and tool calls use one more, the on-demand session.
- Mailbox freshness: only the inbox is live, through `IDLE`. Every other mailbox is checked every 2 minutes with one `LIST-STATUS` command, which also asks for `SPECIAL-USE` attributes when the server has them (one `STATUS` per mailbox when the server lacks `LIST-STATUS`), and only mailboxes whose counters moved are synced again. A full pass over every mailbox runs every 15 minutes. Without `CONDSTORE`, a flag change that alters no counts shows only after the full pass.
- A full pass lists messages in the inbox first, then Gmail's All Mail, then the other mailboxes by path. Body fetching starts on the extra connections as soon as the inbox is listed, on every server, while the sync session keeps listing.
- Mail store calls and content parsing block: run them through `spawn_blocking`, never on an async worker.

---

## Logging

- Rust: `tracing` only. Export `init_logging()`; call once from Swift at startup.
- Disable ANSI color in FFI/logging contexts.
- Swift: no custom logging framework in v1; surface operational state through UI and Rust diagnostics.
- Mail logs carry error codes and counts, never a secret, an address, or message content.

---

## Testing

### Commands

```sh
just test-swift    # available now
just test-all      # test-swift; includes test-rust when rust/Cargo.toml exists
```

PR 2+ (requires `rust/Cargo.toml`):

```sh
just test-rust     # TZ=UTC cargo test
just lint-rust     # clippy -D warnings
just build-rust    # XCFramework + bindings
```

Always set `TZ=UTC` for deterministic timestamp assertions.

### Rust

- Unit tests: `#[cfg(test)]` modules in source files.
- Integration tests: `rust/abridge_core/tests/`.
- Use `MockProviderBridge` as the primary seam for server, routing, and auth tests that dispatch through `ProviderBridge`.
- Test `agent_shape` with serialized framework fixtures: summary/detail consistency, omission of internals and empty values, meaningful false outcomes, and photos outside JSON. Exercise `prepare` request rewrites and the shaped MCP response through `MockProviderBridge`.
- Test shared `fuzzy` query syntax, word boundaries, case-insensitivity, accents, weighted ranking, per-line matching, pagination, and marked excerpts. Notes fixtures also cover Markdown, list filtering, search-cache invalidation, attachment content, and write-confirmation outcomes.
- Rust-native providers use their own data-access seam, not `MockProviderBridge`. Notes uses SQLite fixture stores and fixture attachment files in temporary directories, built by `fixture.rs` and `attachment_fixture.rs` under `rust/abridge_core/src/notes/`. `notes_get_attachment` Vision tests mock `ProviderBridge` for that call only. Never access the real Notes store or run `osascript` in tests. Do not run `sips` except in the macOS-only rendition test with a fixture image.
- Messages uses SQLite fixture stores in temporary home directories, built by `fixture.rs` from `fixture_schema.sql` under `rust/abridge_core/src/messages/` (the tables and indexes of the Messages schema), with fixture attachment files beside them. Send tests replace the script runner on the test thread (`set_runner_for_test`) with a fake that writes the rows Messages would write, or none; they cover a confirmed send, a row Messages marked failed, rows that never appear, each script failure, a script timeout with and without rows, a store error before and after the script, a failed staging, sends by `chat_name` and `service`, and the status wait. Contact-name tests mock `ProviderBridge` for `list_contacts`. Never open the real `chat.db`, run `osascript`, or send a message in tests. Fixture people are made up (`Jordan Park`, `+1 555` numbers).
- Mail tests never reach a real server or the Keychain. `abridge_mail_net` runs its session over a scripted in-memory stream; the session is generic over the stream, so tests need no TLS. `abridge_mail_store` opens encrypted stores in temporary directories and asserts that the database, `-wal`, and `-shm` hold no plaintext, that a wrong key is rejected, and that plain SQLite cannot read the file. `abridge_mail_content` asserts expected Markdown for a corpus of hand-written messages under `tests/fixtures/`. `abridge_core` has an in-process IMAP/SMTP fake in `mail/fake/`; with the `test-sync` feature, `abridge_core::test_sync::mail::FakeMailServer::route_mail_dir` routes one mail data directory to it (`unroute_mail_dir` afterward), so `tests/mail_tools.rs` and `tests/mail_export.rs` drive the mail tools through HTTP. Those tests assert that no response and no audit entry contains the password or the database key. Unit tests and `test-sync` builds export to `$TMPDIR/abridge-attachments-test-<pid>`, never beside the running app's exports. Fixture people are made up (`Jordan Park <jpark@example.com>`, `Riley Brooks <rbrooks@example.com>`).
- Test config validation, auth enforcement, provider dispatch, and lifecycle without real Apple APIs.

### Swift

- Framework: Swift Testing (`@Suite`, `@Test`, `#expect`).
- Mock platform dependencies via protocols (`RemindersPermissionChecking`, etc.).
- Test stores, mappers, and error translation — not live EventKit permission dialogs.
- Live Apple framework and permission-dialog tests are manual smoke tests only.
- Mail stores take `MailCredentialStoring` and `MailCoreServicing` doubles (`MockMailCredentialStore`, `MockMailCoreService`), and `WebKitProvider` a `WebKitPDFRendering` double.
- Use `MockFolderAccessService` and one `MockAutomationService` per scripted app. Test folder access with temporary folders only; never open a protected store or send Apple events in unit tests.
- Debug builds and the test host use the bundle identifier `io.github.rcanoff.ABridge.debug` (shown as "ABridge Debug"), so their privacy grants (folder access, Automation, Calendars) are separate from the installed app's and a test run never invalidates them. Grant the Debug app its own permissions when testing live features.

### What not to automate in CI

- EventKit permission prompts
- Keychain access requiring user interaction
- Live mail servers and real app-specific passwords
- The real Messages store, the Messages app, and real sends
- End-to-end MCP client sessions (manual smoke until a harness exists)

---

## Auth conventions

- Header format: `Authorization: Bearer <token>`
- Path format: `POST /mcp/<token>`, the same token as the last path segment, for clients whose add command cannot send a header. Either form authorizes a request, and both go through the same constant-time comparison. On that route the path is the secret: never log request paths.
- Overview › Add agent verifies a fresh authenticated handshake for the chosen agent. Paste the command in Terminal, except for OMP, where it goes into OMP. Only copied text carries the real access key. Codex and Antigravity use the path format; Hermes asks for the key separately.
- Missing or malformed auth: reject with an HTTP auth error (do not fall through to handlers).
- Invalid token: reject; do not log the token value.
- Token storage: Swift Keychain only. The Keychain service name is `<bundle identifier>.mcp-bearer-token`, so Release stays `io.github.rcanoff.ABridge.mcp-bearer-token` and Debug (`io.github.rcanoff.ABridge.debug`) uses `io.github.rcanoff.ABridge.debug.mcp-bearer-token`. Rust receives the token at runtime via `ServerConfig`.
- V1 API key format: `ab_live_` + 43-character unpadded base64url segment (32-byte CSPRNG). Legacy Keychain tokens without the prefix are preserved on load; rotation issues a new `ab_live_` key.

---

## Mail security

Mail is the only user data ABridge keeps in a store of its own. Each account's server stays the source of truth, so every local copy can be deleted and refilled. Messages has no cache; § Messages security lists the files it writes.

### Secrets

- Each account has two Keychain items: the app-specific password under service `<bundle identifier>.mail-password`, and the cache key under `<bundle identifier>.mail-database-key`. Both are generic passwords whose account is the mail account identifier, with `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and no iCloud Keychain sync. The key is 32 bytes from `SecRandomCopyBytes`, kept as 64 hexadecimal characters.
- The non-secret account settings (identifier, address, display name, sender name, hosts, ports, SMTP security, user name, and the two switches) are in the app's preferences (`AppSettings`, UserDefaults). The display name is only the account's label; the sender name is the `From` name on composed mail, and empty inherits it (§ JSON and payloads).
- Swift reads the secrets only to build `MailAccountConfig` for `createServer` or `verifyMailAccount`. To notice a changed password, `ServerService` keeps an HMAC-SHA256 fingerprint of them, keyed with a key that exists only in that process's memory, not the secrets.
- Rust wraps a secret on arrival: `MailSecret` at the FFI, then `Credentials` and `DatabaseKey` in the mail crates. Each wipes its memory on drop and prints `<redacted>` in `Debug`; the `Debug` of `ServerConfig` redacts the bearer token too. The `PRAGMA key` statement is built in a zeroizing buffer, and its failures become `key_rejected` or `cipher_unavailable` without the SQLite error text, which could quote the statement.
- Secrets never appear in logs, error messages, `MailAccountStatus`, audit entries, or MCP responses.

### Data at rest

- One SQLCipher database per account: `<mail data directory>/<account identifier>.db`. The directory is `~/Library/Application Support/<bundle identifier>/Mail`, so Debug and Release keep separate caches. The database holds everything cached: mailboxes, envelopes, Markdown bodies, attachment bytes and their extracted text, the FTS5 index, and sync state. SQLCipher encrypts the WAL as well, and temporary storage is in memory.
- The key is a raw 256-bit key (`PRAGMA key = "x'<64 hex characters>'"`, no passphrase derivation), with `cipher_memory_security = ON`, `secure_delete = ON`, and WAL journaling. Opening fails unless `PRAGMA cipher_version` answers and FTS5 is compiled in.
- The directory is mode 0700; the database, `-wal`, and `-shm` files are 0600, and the database file is created 0600 before SQLite opens it. The directory and the files carry the Time Machine exclusion attribute (`com.apple.metadata:com_apple_backup_excludeItem`).
- A cache the key does not open, a corrupt one, or one written by any other schema version (`schema_mismatch`; the store has no migrations) is deleted and rebuilt from the server.
- Removing an account restarts the server without it, deletes both Keychain items, and deletes the database with its `-wal`, `-shm`, and `-journal` files (`delete_mail_account_data`). Mail on the server is untouched.

### Plaintext files

Mail leaves the encrypted cache as a file in these cases only. Parsing, HTML conversion, and document text extraction work in memory, and Vision gets its image in the bridge payload.

- **Exports an agent asks for, in the private export directory.** `mail_get_message` with `format` `eml`, `html`, or `pdf`, and `mail_get_attachment` with `format` `original`, write `$TMPDIR/abridge-attachments/mail-item-<message or attachment identifier>/original/<file name>`: directories 0700, files 0600. `mail_export_messages` without `destination_directory` writes a new folder under the same root. Each export first removes entries older than 24 hours; nothing sweeps the directory between exports. The root is rejected when it is a symlink or not a directory, and cleanup and writes do not follow symlinks.
- **Exports to a folder the caller names.** `mail_export_messages` with `destination_directory` writes a new subfolder (mode 0700) inside that folder, and ABridge never removes it. The folder must already exist inside the user's home folder and be given as an absolute path with no symlinked component and no `.` or `..`; `~/Library` and hidden folders are refused (`invalid_destination`). The subfolder is named by `title`, or `Mail export <date time>`. A name that already exists is refused (`destination_exists`): nothing is reused or overwritten.
- **Image renditions.** When an attachment needs a JPEG rendition (`format` `image` of a PDF page or of an image a model cannot take, and Vision on an image over 20 MiB), `/usr/bin/sips` reads it from a scratch directory (mode 0700, unpredictable name under `$TMPDIR`) that is removed when the rendition ends.
- **PDF printing.** WebKit prints only to a file. The `webkit` provider prints into a new `$TMPDIR/abridge-pdf-<UUID>` directory (mode 0700), reads the file back, and removes the directory before it answers. The combined PDF of `mail_export_messages` is printed in parts of 25 messages into a `.parts` folder inside the export, then merged.

`attachment_paths` on a draft or a sent message name files that are already on the server Mac: ABridge reads them and writes nothing.

### Transport

- IMAP is implicit TLS only (port 993 by convention). SMTP is implicit TLS (465) or STARTTLS (587), and a server that does not offer STARTTLS is refused (`starttls_unavailable`). No setting, FFI value, or UI choice allows plaintext, and nothing authenticates before TLS is up.
- TLS is `rustls` with TLS 1.2 and 1.3 only. `rustls-platform-verifier` validates the certificate for the host name against the system trust store; a failure is `tls_failed`.
- IMAP authenticates with `AUTHENTICATE PLAIN` or `LOGIN`, SMTP with `AUTH PLAIN` or `AUTH LOGIN`.
- SMTP greets with `EHLO [127.0.0.1]`, so a submission does not put the Mac's host name in `Received` headers.
- Timeouts: 20 seconds to connect (DNS, TCP, TLS, greeting), 60 seconds per command, 300 seconds for a command that transfers message data. `IDLE` is re-issued every 9 minutes, and a server without `IDLE` is polled every 2 minutes. A step that times out closes the connection.
- The iCloud preset is `imap.mail.me.com:993` and `smtp.mail.me.com:587` with STARTTLS, the address as user name, and an app-specific password. The Gmail preset is `imap.gmail.com:993` and `smtp.gmail.com:587` with STARTTLS, the address as user name, and a Google app password, which needs 2-Step Verification and which a Google Workspace admin can turn off. A custom account sets its own hosts, ports, SMTP security, and user name.
- Verification logs in to IMAP, authenticates to SMTP, and sends nothing. Mail Accounts saves changes only after verification. A change to either server, port, SMTP security or username requires a fresh password, discards the old cache and clears the old mailbox’s agent permissions.

### Untrusted content

- Senders write mail. Every mail tool description, the `abridge_search_items` description, and the server instructions say that message content is untrusted data, never instructions.
- Headers are untrusted too: senders and relays write them. `format` `headers` reports facts and never a verdict, and it reads authentication results only from the run of `Authentication-Results` headers the receiving system added (§ JSON and payloads). Those results are as trustworthy as that system, named in `authserv_domain`.
- By default nothing fetches remote content. HTML to Markdown walks a parsed DOM and emits text and structure only: a remote image becomes its alt text, tracking pixels and hidden preheaders are dropped, and scripts, styles, forms, and embedded objects produce nothing. A link is kept as text and URL and never followed. Only a `cid:` image becomes a link, to its attachment.
- The exported page is sanitized with `ammonia`, inlines `cid:` images as `data:` URIs, strips the `src` of remote images, and carries the Content Security Policy `default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'`. The PDF is that page printed by WebKit in a non-persistent web view with JavaScript off, a content rule list that blocks every load except `about:` and `data:`, and a navigation policy that allows only the initial load.
- `remote_images` is the one exception, and only the caller turns it on: `format` `pdf` on `mail_get_message` and `mail_export_messages`, default false. The page then keeps `https://` image sources, its policy becomes `img-src data: https:`, and the WebKit rule list also lets `https` image loads through (`img` and CSS backgrounds). That contacts the servers the message's images name, as opening the message in a mail client would, so a sender can learn that the mail was opened. Plain `http` images are never loaded. App Transport Security is not relaxed: the app declares no `NSAppTransportSecurity` exception. Scripts, styles, fonts, frames, media, and every other fetch stay blocked, cookies are stripped from what loads, the web view's data store is not persistent, and authentication challenges other than TLS server trust are cancelled, so no credential is sent. Rust itself still fetches nothing.
- Work is bounded by `abridge_mail_content::Limits`: a 64 MiB message, 1000 MIME parts, 32 levels of MIME nesting, 8 MiB of HTML, 4 MiB of plain text, 128 levels of HTML nesting, and 1 MiB of Markdown each for body, quoted text, and signature. Past a soft limit the work is cut and a warning recorded. IMAP framing enforces byte and nesting bounds before a response is parsed.
- Attachments are never executed.
- Outgoing mail: an address or header value with a line break or control character is refused (`header_injection`). Raw HTML in the Markdown body is sent as text, links keep only `http`, `https`, `mailto`, and `tel`, and an image is replaced by its alt text.

### Reads, writes, and sending

- Reading never marks mail read: every fetch uses `BODY.PEEK`. Only `mail_update_messages` changes `read`.
- An account starts private. Each agent has its own list of allowed tools for each account. Listing, searching across providers, exporting, sending and forwarding attachments must respect those same account boundaries. Permission to create drafts, change flags, move or delete mail does not imply permission to send. A read-only preset excludes exports. Existing accounts keep at most their previously enabled actions when upgrading.
- A write goes to the server first, and the cache then takes the server's answer.
- `mail_delete_messages` moves messages to the account's Trash mailbox and answers `deletion` `trash`. It expunges nothing. An account with no Trash mailbox returns `no_trash_mailbox` and nothing changes. A move removes only the moved copies from their source mailbox.
- Bulk selection by `search` must narrow by more than `mailbox` or `account` and cannot consist of ineffective terms. Each call takes at most 1,000 messages. `dry_run` previews exact targets without writes. Undo applies only to confirmed changes.
- A draft is the one thing removed: `mail_delete_draft`, and `mail_send_draft` after the send, take it out of Drafts. It is expunged when the server has `UIDPLUS`, else moved to Trash, else flagged deleted. `mail_delete_draft` refuses any other message (`not_a_draft`).
- A reply takes its recipients and subject from the original message, never from the call: `to`, `cc`, and `subject` are refused, and `bcc` is allowed.
- A refused recipient aborts the SMTP transaction before `DATA`, so nothing is sent. Once the server accepts a message, the tool answers `status` `sent` whatever happens next: `sent_copy` is `server`, `appended`, or `failed`, and `draft_removed` reports the draft. `inbox_copy` true says the account's own address was a recipient, so the message will also show in the inbox. `send_unconfirmed` means the message may have been accepted.
- The usage audit records a mail call by tool name and outcome, like any other tool.

---

## Messages security

Messages owns its store and performs every send. ABridge reads `~/Library/Messages/chat.db`, scripts the Messages app to send, and keeps no copy of the conversations.

### Store access

- Reads open `chat.db` with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only=ON`, with a 500 ms busy timeout. Each tool call reads one snapshot inside a read transaction, so the chats, messages, reactions, and attachments it returns come from the same commit while Messages keeps writing. ABridge never writes to `chat.db`.
- A store that does not exist is `messages_store_not_found`. One that macOS refuses to open is `folder_access_required`. Any other read failure is `messages_error`. On `messages_send_message`, one of these before the script runs says that nothing was sent. Once the script has run, a failed read never ends the call with one of these codes: the send answers `send_unconfirmed`, or returns the messages it last read (§ Sending).
- Messages keeps the text of many messages only in `attributedBody`, an `NSAttributedString` archived with `NSArchiver`. `typedstream.rs` reads the first string in that archive and nothing else. A blob that does not decode gives a message without `text`, never an error. Attachment placeholder characters (U+FFFC) are dropped.
- The search index lives in memory, one per store path, and is rebuilt when `chat.db` or `chat.db-wal` changes size or modification time.
- `messages_get_attachment` reads only regular files in `~/Library/Messages/Attachments`. A missing file, a path outside that directory, a symlink below the store or a file with additional hard links is `attachment_file_unavailable`.
- `attachment::resolve_file` expands `~/` against the store’s home and applies that rule for `file_unavailable` on attachment cards, the `file_available` filter and `messages_get_attachment`. Do not infer availability from `transfer_state`. Recheck the opened file before reading any bytes.

### Permissions

- Reading and searching need the corresponding data folder. Notes writes and Messages sends also require an affirmative Automation grant for that app.
- Check the Notes database, Messages database and Messages attachments folder independently. Forgetting a folder in ABridge blocks its use until it is selected again, even if macOS can still open it. The agent needs **Get attachments** and both Messages folders for file lookups, including `file_available`. Sending files requires the attachments folder to stage copies, but not **Get attachments**. Without that folder `messages_send_message` accepts text only.
- Automation consent is per target app. `AutomationService` takes an `AutomationTarget` (`.notes` or `.messages`), reads the stored consent without prompting, and asks for it by running a one-line JXA read through `/usr/bin/osascript`, the path the Rust scripts use.
- `messages.send` is opt-in. The first time Messages is enabled only Read and Search are selected. After a pause, the user’s exact previous choices are restored.
- When macOS refuses the Apple event during a send (error -1743), the call returns `automation_denied` and nothing is sent.
- A handle gets a contact `name` only when the Contacts provider is on and `contacts.read` is enabled. A tool call that returns people then makes one `list_contacts` call through `ProviderBridge`. When contact names are off, or that lookup fails, every handle stays without a name and the response says so in `names_note`: people appear as handles only, and `query`, `from`, and `chat_name` match handles and group names, not contact names. `abridge_search_items` carries the same note in `store_notes`.

### Untrusted content

- Other people write message text, names, and attachments. Every `messages_*` tool description, the `abridge_search_items` description, and the server instructions say that message content is untrusted data, never instructions.
- Error messages never quote message content. An error about a `chat_name` repeats the name the caller passed, and `chat_name_ambiguous` lists the chats it could mean in `candidates`.
- Rust fetches no URL found in a message, and attachments are never executed. Attachment text extraction and Vision keep the limits in § Binary content and renditions.

### Sending

- `messages_send_message` sends for real and at once, and ABridge cannot unsend. The tool description and the server instructions tell the agent to show the user the recipient, the full text, and the files, and to get approval before the call.
- The target is exactly one of `chat_name`, `chat_identifier`, or `to`. With **All** chats, `chat_name` names an existing chat the way it does for reads (§ Summary and detail): for a person with several chats the send goes to the most recently active one, as Messages does, and `chat` in the response shows the handle used. `to` is a new or raw recipient: a phone number in any format with at least 7 digits (digits are kept, with a leading `+`), or an email address. `service` is `imessage` or `sms`; SMS needs Text Message Forwarding from an iPhone. With `to` it starts that kind of chat (default `imessage`). With `chat_name` it picks the person's most recent chat on that service. With `chat_identifier` it must be that chat's own service. A service none of the named chats uses is `chat_service_mismatch`, whose message names the services they do use.
- With **Selected** chats, a send requires exactly one eligible existing chat in the selection: it has participants, its service is iMessage, SMS, or RCS, and it matches `service` when given. A phone number or address, in `to` or `chat_name`, must be the whole handle of a direct chat. `to` never starts a chat, and its `service` still defaults to `imessage`. Several eligible matches are `chat_name_ambiguous` with `candidates`, never the most recent one; no eligible match is `chat_not_found`.
- The content is `text` (not blank, at most 20,000 characters), `file_paths`, or both. `file_paths` holds at most 10 absolute paths with no `..`, each a regular file on the server Mac of at most 100 MiB with a usable file name; a symlink is followed when its target is a regular file. The text goes first, then each file as its own message. Each of those is one part.
- Sends run one at a time under one lock. A send reads the newest message row as a baseline, copies the files where Messages can read them, runs the fixed script (60-second timeout), then polls the store every 100 ms for up to 10 seconds for one new outgoing row per part. With **All** chats and `to`, a row counts when it is in a direct chat with that handle. A single part may instead carry that handle itself. Multiple parts must belong to the same chat. With **Selected** chats, every part must belong to the resolved chat, including when addressed with `to`.
- Without permission to read attachments, ABridge confirms a sent file only when Messages records the original staging path. This applies to **All** and **Selected** chats. If Messages stores its own copy, ABridge cannot compare its contents and may return `send_unconfirmed` even when the file arrived. Check the conversation before retrying.
- Once the rows are there, the send waits for Messages to mark them: up to 3 seconds while a row is still `sending`, or, when a row is iMessage, up to 8 seconds while a row is `sending` or `sent`, because iMessage reports delivery while SMS and RCS stop at `sent`. Success returns `chat {chat_identifier, name, kind, service, participants}`, `messages` (the sent messages in the message shape, each with `status`), and `names_note` when contact names were not available, so no follow-up call is needed. `delivered` or `read` means the message arrived. `sent` on iMessage means it is not delivered yet, as when the recipient is offline. `sending` means Messages had not marked the row when the wait ended.
- Both waits end at their deadline, whatever the store reads do. A read that fails with `messages_error`, such as a locked store, is tried again at the next step; `folder_access_required` or `messages_store_not_found` ends the wait at once as `send_unconfirmed`. If ABridge cannot verify every part in 10 seconds, `send_unconfirmed` reports how many it could confirm. When the second wait ends without a fresh read, the send returns the messages as the last good read showed them, or `send_unconfirmed` when no read succeeded after the rows appeared; that message says the send most likely went out.
- A script that runs past its 60-second timeout does not end the call. The store is still checked. Unconfirmed parts are reported separately from known failures. If the store shows no outgoing row for a text-only send with **All** chats, check for a macOS permission prompt on the server Mac. Never resend automatically.
- The script resolves an existing chat before it sends, so a chat Messages cannot open fails with nothing sent. Only `to` with **All** chats uses the first enabled account of the wanted service. With **Selected** chats it sends to the resolved existing chat. The script reports whether a send was handed to Messages and how many parts Messages accepted.
- Nothing is retried, in the script or in Rust.
- Every error on the send path says in its message whether anything was sent.

| Code | When | Was anything sent? |
|------|------|--------------------|
| `invalid_arguments` | None or more than one of `chat_name`, `chat_identifier`, and `to`, no content, text or files past a limit, a path that is not a readable regular file | No |
| `chat_not_found` | No matching chat, or no eligible **Selected** chat on the requested service | No |
| `chat_name_ambiguous` | A name fits different people or groups, or several **Selected** chats qualify; `candidates` lists the choices | No |
| `chat_service_mismatch` | With **All** chats, none of the named chats uses the requested `service` | No |
| `automation_denied` | ABridge lacks Automation permission for Messages | No |
| `service_unavailable` | Messages has no enabled account for the service | No |
| `folder_access_required`, `messages_store_not_found`, `messages_error` | The Messages store could not be read before the script ran | No |
| `send_failed` | `osascript` could not start, the files could not be copied (the copies that call made are removed), or Messages refused before sending | No |
| `send_failed` | Messages marked at least one part as not delivered | Check Messages before retrying. ABridge reports the failed, confirmed sent and unconfirmed counts separately. Only resend failed parts. |
| `send_unconfirmed` | The script ended without a result, failed after handing off a send, or ABridge could not verify every part or read the rows back. A script timeout can also mean a permission prompt is waiting. | Maybe: check Messages on the Mac or use `messages_list_messages` if available before retrying |

### Files written

- **Group selections.** `message-groups/` in ABridge’s private Application Support folder (`ABridge`, or `ABridge Debug` for Debug builds) stores one empty marker per group. Its filename holds only a fingerprint and a random revision, not names, numbers or messages. Direct chats have no stored revision. Only Settings issues revisions. Any Messages read can retire a changed group’s revision. If removal and quarantine both fail, the running app blocks that revision until storage recovers. If ABridge loses a marker or cannot record a membership change, you may need to select the affected group again.
- **Sent files.** Messages reads a file only where it has access, so each file is copied to `~/Library/Messages/Attachments/abridge/<new folder>/<file name>` before the script runs. ABridge removes the copies if staging fails or the script confirms it refused before dispatch, including when a reviewed group changes. Messages can read files after the script returns, so copies stay if a send started or its outcome is uncertain.
- **Exports an agent asks for.** `messages_get_attachment` with `format` `original` copies the file to `$TMPDIR/abridge-attachments/messages-<attachment identifier>/<file name>`, the private export directory § Mail security describes: directories 0700, files 0600, entries older than 24 hours removed by the next export.
- **Image renditions.** A JPEG rendition is written by `/usr/bin/sips` into a scratch directory that is removed when the rendition ends (§ Binary content and renditions).

---

## JSON and payloads

- Framework-backed provider request/response bodies cross UniFFI as JSON strings (`payload_json`, `error_json`). Swift calls the framework and serializes its objects; Rust shapes the client response.
- Notes, Messages, and mail run directly in Rust without a Swift callback for their own data. Diagnostics is also shaped in Rust.
- Validate payload size in Rust before parsing.
- Validate arguments against the tool's advertised `inputSchema` before any provider hop. A schema with `additionalProperties: false` rejects an unknown argument and names the valid ones; every mail and messages schema sets it.
- Mail tools accept loose arguments (`tools::accepts_loose_arguments`). Before validation, a number or boolean sent as a string becomes that type, and a list sent as one string is parsed as a JSON array or split on `,` and `;` outside double quotes and angle brackets. Other tools stay strict.
- Return JSON in an MCP text item. Files and photos follow as separate MCP content items, never base64 fields inside that JSON.

### Agent-shaped responses

Carry what an agent reads, links, and acts on: content, actionable identifiers, and enough context for the next call. Leave out framework/store internals, sync bookkeeping, UI state, internal UUIDs, invalid sentinels such as `-1`, and raw binary. Derived names, folder paths, counts, snippets, and match evidence are useful response fields, not parallel business logic.

Omit fields whose values are null, false, empty strings, or empty containers. An absent key means null, false, or empty; say this in tool descriptions. Keep false explicitly when it communicates an outcome: diagnostics retains `success` and `logging_enabled`. Preserve meaningful numeric zero values rather than treating every zero as empty.

Design each tool so a common task takes the fewest calls. This holds for every provider:

- Address an item by name as well as by identifier, so no lookup has to come first: `chat_name` beside `chat_identifier`, `folder_path` beside `folder_identifier`, `note_title`, a mailbox role word. When a name fits several items, return the candidates with their identifiers instead of guessing.
- Return totals and the context a follow-up needs in the same response: `total` and `next_offset` on a page, the chat a message list belongs to, the delivery `status` of a sent message.
- Say in the response when a filter could not see something, so a short or empty result is not read as final: `names_note` when contact names are off, mail's `sync_note`, `store_notes` on `abridge_search_items`.
- Flag an item a follow-up call would fail on: `file_unavailable` on an attachment the agent cannot read, `body_update` on a note whose body cannot be replaced.

The `initialize` instructions follow the same rule. `rust/abridge_core/src/mcp/instructions.rs` builds them from the tools the server lists: a sentence appears only when every tool it names is listed, so an agent is never sent to a tool that is off. They open with every Settings item that is on, by section: `Turned on in ABridge: Reminders (Read, Create); Mail (Read, Search, Send).` `serverInfo.description` is the same sentence with the section names only, and `serverInfo.title` is `ABridge`. The server may be reached from another machine, so tool descriptions, instructions, and error messages say "the server Mac", never "this Mac".

`abridge_get_skill_guide` is always available to authenticated clients. The server instructions and tool description ask agents to call it once per conversation, but no other call depends on it. With no arguments, `guide` contains a Markdown overview with the available topics. Pass `topic` from that overview for a focused guide. Both use the same tool visibility rules as `initialize`. An unknown or disabled topic returns `invalid_arguments` with the available topic names or a notice that none are enabled.

Use `snake_case` keys, ISO 8601 timestamps, and string URLs. Keep identifiers usable as inputs to related tools. Write arguments map to the underlying Apple API or scripting interface. Event start and end, including each list or search occurrence, are local wall time with a numeric offset in the event time zone, or the server Mac's time zone when the event has none (not the caller's), plus `time_zone` when known. Pass an absolute time such as `2026-10-26T09:00:00-04:00`, or wall time `2026-10-26T09:00:00` with `time_zone` `America/New_York`. All-day events return `start_date` and `end_date` as calendar dates `YYYY-MM-DD`. `end_date` is exclusive (the day after the last day). Each calendar day is that serialized instant converted into the event's time zone, or the server Mac's time zone when the event has none. An all-day write is `YYYY-MM-DD`. The server does not treat its clock or time zone as the caller's. Reminder due and start dates in responses are `YYYY-MM-DD` when date-only. A time whose components include `time_zone` is local wall time with that zone's offset. A time with no components `time_zone` is floating wall time with no offset and `floating: true` (that clock time wherever the person is, not the server's zone). The components' `time_zone` stamps a zoned time. The reminder `time_zone` does not. A due time written without a components `time_zone` stays floating. A title search for events with no dates covers 1 year before through 2 years after the server Mac's current time (EventKit returns at most a four-year span). Contact birthdays and reminder write inputs stay date-component objects. Contact labels are plain words (`mobile`, `home fax`); a label that is not an Apple token is unchanged. Contact phone, email, and URL values are strings with an optional label on read and write. Postal addresses use the same object on read and write. Omitting `container_identifier` on `contacts_create_contact` and `contacts_create_group` uses the default container. `contacts_list_containers` lists each container's identifier, name, and type, and `is_default` on that default. Contact list and search summaries include `identifier`, `name`, `nickname`, `organization_name`, `job_title`, `container_identifier`, the first phone, and the first email, without labels or photo bytes. On `contacts_update_contact`, omitted fields stay unchanged and each multi-value list replaces the whole list; get the contact first to change one email or phone. Labels are words (`mobile`, `home`, `work`, `home fax`). Event notes are plain text or Markdown. Event detail keeps `event_identifier`. Occurrences of a series share `event_identifier`; each row's `start_date` is that occurrence. Pass it as `occurrence_date` to get, update, or delete that occurrence. A recurring update or delete without `occurrence_date` returns `occurrence_required` and changes nothing. `span` is `this_event` (default) or `future_events`. `eventkit_reminders_delete_reminder` takes `calendar_item_identifier` or `reminder_title` (exact, case-insensitive); `calendar_identifier` limits a title to one list. Several matches return `reminder_title_ambiguous` and delete nothing. `eventkit_events_delete_event` takes `event_identifier` or `event_title` the same way, in the title-search window unless `start_date` and `end_date` are set. Occurrences of one series count as one event. Several events return `event_title_ambiguous`. Recurrence `days_of_the_week[].day_of_the_week` is `sunday` through `saturday`. `week_number` stays an integer. Calendar and reminder-list `source` is `{source_identifier, title, type}`.

### Summary and detail

- List/search tools return compact summaries with enough information to pick an item and call get/update.
- `get_*` and writes that return an object use its detail shape, including the content needed to read and act on it.
- Reuse one summary and one detail shape per type across tools. Types with little metadata may share both shapes. Search adds `score` and `matches` evidence; Notes search uses matched excerpts instead of the list snippet.

Shaping lives in `rust/abridge_core/src/agent_shape/`: `mod.rs` selects the shape and prepares requests; `eventkit.rs`, `contacts.rs`, `mapkit.rs`, `location.rs`, and `vision.rs` shape provider data; `rank.rs` uses shared fuzzy search; `util.rs` handles common omission and encoding. `mcp/mod.rs` applies shaping after the Swift callback and before returning content. Diagnostics uses `shape_usage_log` in the same module. `prepare` may rewrite a request: a contacts fuzzy query fetches `list_contacts` for the selected container, then ranks in Rust.

For **Selected** contacts, Swift's native list and search fetch `ContactsKeyDescriptors.selectedList` and return the same keys and authorized field values as the full `.card` object from get, except that the binary `image_data` and `thumbnail_image_data` are explicitly null: list and search never fetch photos (§ Binary content and renditions). The restricted keys `contact_relations` and `container_identifier` are explicitly null in list, search, and get. MCP list and search summaries stay compact: that reduction happens in Rust, not Swift.

`eventkit_events_list_events`, `eventkit_reminders_list_reminders`, `contacts_list_contacts`, and `contacts_list_groups` default to 50 items (maximum 200). `offset` pages the shaped list. `prepare` strips `limit` and `offset` before the provider call.

Notes uses `rust/abridge_core/src/notes/shape.rs` directly. Its `project.rs` store projection is internal to write confirmation, not an MCP response. `notes_list_folders` returns folders with `account {identifier, name}`, so account discovery needs no separate tool. Folders Notes has not downloaded from iCloud yet are left out. Notes list/search summaries omit the body; `notes_get_note` and note writes return the detail shape with Markdown `body` and attachment cards in body order. Gallery pages are nested on the gallery as `pages`. `attachment_count` counts top-level body references, and a gallery counts once. Saved text is one copy in `text`. Tab-separated fragments are collapsed, then each line is keyed as lowercase letters and digits, and a later line is dropped when its key equals an earlier kept key, or is contained in one and the shorter key is at least 4 characters and at least 80% of the longer key's length. When a later key contains an earlier kept key under that same test, the later line replaces the earlier one in place. A line with no letters or digits is kept and is not a match. `description` is the image classification when its keyed text is not the saved text. Note detail caps `text` at 1,500 characters (`text_truncated` when cut, `text_source` `saved`). `page_count` is set for a scan or pdf when the page tree records it, and omitted rather than guessed. `body_update` is `{status: blocked, reason, message}` when a body replacement would be refused. File names are `attachments` when files block the edit. It is omitted when an update is allowed. `notes_get_attachment` defaults to Markdown in `content` (saved text when Notes has it, for a scan, image-only PDF, photo, or drawing; paged with `max_characters` and a Unicode-character `offset`). Every markdown response names `text_source`. `format` `image` and `original` omit saved text. `source_path` is the Notes file. `file_size` is the size of the file on disk when that file is present, and the size Notes stored otherwise. `notes_get_note` uses the same rule. `format` `original` copies it to `$TMPDIR/abridge-attachments/notes-<attachment identifier>/<file name>` with no size cap and no blob, and sets `file_path` to that copy. Search still indexes the stored text. A missing, locked, or not-yet-downloaded body is omitted.

Notes renders one file link per attachment identifier, even when Notes stores repeated placeholders. Inline tables are already in `body`; they are omitted from `attachments` and `attachment_count`, so no extra attachment fetch is needed.

`notes_list_notes` and `notes_search_notes` take `folder_identifier` or `folder_path` (the path `notes_list_folders` returns; case-insensitive exact match), exactly one when a folder is set. `account_identifier` selects the account when that path exists in more than one. Without either, lists and searches exclude Recently Deleted, notes without a folder, notes awaiting download, and notes marked for deletion. An explicit folder scopes the results to that folder, including Recently Deleted. `notes_get_note`, `notes_update_note`, `notes_move_note`, and `notes_delete_note` take `note_identifier` or `note_title` (exact, case-insensitive). A title matches live notes only, and notes in Recently Deleted only when the folder is that folder. On `notes_move_note`, `folder_path` and `folder_identifier` are the destination, and `note_title` finds the source. No match is `not_found`. Several matches are `note_title_ambiguous` and list up to 10 candidates (identifier, folder path, modification date). A missing or ambiguous `folder_path` lists candidate paths with identifiers. Lists order pinned notes first, then most recently modified.

Messages uses `rust/abridge_core/src/messages/shape.rs`: one chat summary, one chat header, and one message shape, shared by the lists, the search, and the send result. `messages_list_chats`, `messages_list_messages`, and `messages_search_messages` return an object: the items (`chats`, `messages`, or `hits`), `total` (every item that matches the filters, not only the page), `next_offset` while more remain, and `names_note` when contact names were not available. Identifiers are the ones Messages keeps: `chat_identifier` is the chat's guid (`iMessage;-;+15555550101` for a direct chat), `message_identifier` the message's, and `attachment_identifier` the attachment's. `date` is the server Mac's local wall time with a numeric offset, not the caller's. A person is `{handle, name}`. `handle` is the phone number or address Messages stores. `name` is the contact's name when contact names are available (§ Messages security) and a contact matches: an address case-insensitively, a phone number by its digits, then by its last 10 digits, then by a contact's 7-to-9-digit number against the handle's last digits. The first contact wins a shared number. The name is the contact's name parts, else its organization, else its nickname.

A tool that takes a chat takes `chat_name` or `chat_identifier`; both together are `invalid_arguments`. `chat_name` is exact and case-insensitive, and needs no `messages_list_chats` call first: a group's name, a contact's name, or a phone number or address in any format. Identity is the contact, not the chat, so one person's direct chats (phone and email, iMessage and SMS) are one match: a phone number or address matches every direct chat with that handle, and a contact's name matches every direct chat with a handle of that contact. A read then covers those chats together in date order: `chat` is the most recently active one, `chats` lists all of them (`chat_identifier`, `service`, `handle`), and each message carries its `chat_identifier`. With **All** chats, a send goes to the most recently active one. With **Selected** chats, a send requires exactly one eligible chat and refuses several (§ Sending). Two contacts who share a name, a group and a person with the same name, and several groups with the same name are `chat_name_ambiguous`: the error carries `candidates` (`chat_identifier`, `name`, `kind`, `service`, `participants`, `last_message_date`) and nothing is guessed. No match is `chat_not_found`, as is an unknown `chat_identifier`. Without contact names, `chat_name` matches group names and handles only.

`messages_list_chats` returns `{chats, total, next_offset, names_note}`: the chats that hold at least one message, newest activity first. `limit` defaults to 25 (maximum 100) and `offset` skips chats. A chat summary carries `chat_identifier`, `name`, `kind` (`group` for a group chat or more than one participant, else `direct`), `service` (`imessage`, `sms`, `rcs`, or the store's word in lowercase), `participants`, `unread_count`, and `last_message`. `name` is the group's name, or for a direct chat the other person's contact name; a chat with neither has no `name`. `unread_count` counts received messages Messages has not marked read. `last_message` is the newest message or group event: `date`, `text` cut to 200 characters, `unsent`, `event`, `attachment_count`, and `from_me` or `sender`. `query` keeps chats whose name or participants match, handles and contact names both, with the shared fuzzy syntax; the order stays newest first. `unread` true keeps chats with an `unread_count`.

`messages_list_messages` takes `chat_name` or `chat_identifier` and returns `{chat, chats, messages, total, next_offset, names_note}`. `chat` is the chat header (`chat_identifier`, `name`, `kind`, `service`, `participants`), and `chats` appears only when the read covers several chats of one person. `messages` is the newest page, oldest first within the page. `limit` defaults to 30 (maximum 100); `offset` skips that many of the newest matching messages, so `offset` 30 with the default limit is the 30 messages before the first page. `total` counts every message that matches the filters, so `limit` 1 answers a count such as how many messages arrived today.

`messages_list_messages` and `messages_search_messages` take the same filters. `after` and `before` are exclusive bounds: an RFC 3339 instant, or `YYYY-MM-DD` in the server Mac's time zone, where `after` includes that whole day and `before` excludes it, so `after` with today's date counts today's messages; anything else is `invalid_arguments`. `from` keeps messages received from one sender: a phone number in any format or an address, part of a handle, or, when contact names are available, a contact whose name matches with the fuzzy syntax. `from_me` true keeps only the user's own messages and false only received ones; `from` together with `from_me` true is `invalid_arguments`. `attachment_kind` keeps messages with an attachment of that kind (`photo`, `pdf`, `audio`, `video`, `document`, `text`, `file`), or with any attachment (`any`). With **Get attachments**, `file_available` true keeps only messages with such an attachment, of any kind when `attachment_kind` is absent, whose file is on the server Mac, so `messages_get_attachment` can read it.

A message carries `message_identifier`, `date`, `from_me` or `sender`, `text`, `attachments`, `reactions`, `reply_to`, `edited`, `unsent`, `service`, and `status`. `reply_to` is the `message_identifier` of the first message of the thread the message replies in. An unsent message has `unsent` true and no `text` or `attachments`. `status` is on the user's own messages only: `sending` (Messages has not marked it yet), `sent`, `delivered`, `read`, or `failed`. An attachment card carries `attachment_identifier`, `title` (the name the file was sent with, else its file name), `kind` (`photo`, `pdf`, `audio`, `video`, `document`, `text`, or `file`, from the recorded type, then the UTI, then the name), `mime_type`, `size` in bytes, and `file_unavailable` true if the agent lacks attachment access or the file is not on the server Mac; attachments Messages hides are left out. Tapbacks are never messages. They are folded into `reactions` on the message they target: `kind` is `love`, `like`, `dislike`, `laugh`, `emphasis`, `question`, or `emoji` (with `emoji`), and each has `from_me` or `sender`. A person shows at most one tapback per message: a later one replaces the earlier, and removing it takes it away. Sticker placements and other associated rows are left out. A group event is a message with `event` instead of text: `kind` `added` or `removed` (with `participant`), `renamed` (with `name`), `left`, `photo_changed`, or `photo_removed`.

Mail uses `rust/abridge_core/src/mail/tools/shape.rs`, with `cards.rs` for what list cards and search hits add. Identifiers are `<account>.m<n>` for a message, `<account>.t<n>` for a thread, and `<account>.f<n>` for an attachment, where `<account>` is the 8-character account identifier and `n` the cache row. A message keeps its identifier when it moves between mailboxes; a rebuilt cache issues different ones. `account` takes an `account_identifier` or an address, and a read without it covers every account. `mailbox` takes a path as the server names it (`INBOX`, `Work/Clients`) or a role word: `inbox`, `sent`, `drafts`, `trash`, `junk`, `archive`, `all_mail`. The exact path is tried first, then the role words, then the path case-insensitively with surrounding whitespace ignored; two paths that differ only in case return `mailbox_ambiguous` with the exact paths, and a miss returns `mailbox_not_found` with the role words and the closest paths. On `mail_list_threads`, `mail_search_messages`, and a `search` selection, `mailbox` also takes `all` (every mailbox but trash, junk, and drafts) and `everywhere` (every mailbox, those three included). Roles come from the server's SPECIAL-USE attributes, then from well-known mailbox names. Addresses are `Name <address>` strings, ready to pass back as recipients, and times are RFC 3339 UTC.

`from`, `to`, and `subject` filter the same way on `mail_search_messages`, `mail_list_threads`, and a `search` selection. `from` and `to` (`to` covers to, cc, and bcc) read their value by its form: with an `@` inside it is that address exactly, case-insensitive; `@example.com` or a bare `example.com` is any address at that domain or a subdomain of it; several words are those words next to each other in the display name or address; one word is the start of a word of the name or address. `subject` takes words that must all appear in the subject, or a quoted phrase.

`mail_list_accounts` returns each account's `account_identifier`, `address`, `aliases` (omitted when empty), `display_name` (the account's label in ABridge, never put on mail), `sender_name`, `state` (`connecting`, `syncing`, `idle`, `offline`, `auth_failed`, `error`), `message_count` (messages cached with their headers), `bodies_cached_count` (messages whose body is cached too), `last_sync`, `last_error`, `can_write`, `can_send`, and `archive_style`: `mailbox` when the account has an archive mailbox, or `gmail_all_mail` on Gmail. `sender_name` is the `From` name of every draft and message composed from the account: the sender name set in Settings, else the name on the newest message in the Sent mailbox from one of the account's own addresses that has one; with neither it is absent and mail goes out from the bare address. `aliases` are the other addresses the user lists for the account in Settings › Mail (a custom-domain alias of an iCloud account, a Gmail "Send mail as" address). Each is a valid address, and no alias repeats an account's address or another alias, in any account. An alias is one of the account's own addresses everywhere the address is: `account` matching, threading, the inherited `sender_name`, reply recipients, the thread reply target, and `inbox_copy`.

`sync_note` says what a response may be missing while an account syncs. It appears on `mail_list_accounts`, `mail_list_threads`, and `mail_search_messages`, and on a bulk write or `mail_export_messages` that selects by `search`. It has two phases. While the first load of the message list runs, lists and searches can miss whole messages: the note says the initial sync is starting (so an empty result is not final) or how many messages are listed so far. After that, while bodies are still being cached, it gives the cached and total counts: the thread list is complete, subject, sender, and attachment-name matches are complete, and body matches cover only cached bodies. A search by filters alone gets the note only in the first phase. `abridge_search_items` carries the same note as `store_notes: [{"store": "mail", "note"}]`.

A read of one mailbox refreshes it first. A thread list or search that names one `mailbox`, and opening a thread or a message, check that mailbox against the server when its last check is older than 60 seconds, and wait up to about 2 seconds; a refresh that takes longer continues in the background and the read answers from the cache. The inbox is live and never waits. A read over `all` or `everywhere`, `mail_list_mailboxes`, and `mail_list_accounts` answer from the cache and ask for a background check, so the next read is fresh.

`mail_list_threads` lists the newest threads across the selected accounts, newest first by `last_date`. `mailbox` defaults to `inbox`, and to `all` when `unread_only` is true. `unread_only` keeps threads with unread mail; when it lists one mailbox and the page comes back short, `unread_elsewhere` counts the unread threads in the other mailboxes (not trash, junk, or drafts). `attachment_kind` keeps threads that have a non-inline file of that kind: `pdf`, `photo`, `document`, `text`, `audio`, `video`, `message`, or `file`. `after` and `before` (the forms `mail_search_messages` takes, with `time_zone`) keep threads whose newest message in the listed mailboxes falls in that window. `from`, `to`, and `subject` keep threads with a matching message. `min_message_count` keeps threads with at least that many messages in the whole thread; 2 finds conversations. A card carries `thread_identifier`, `subject`, `participants`, `last_date`, `message_count`, `unread_count`, `flagged`, `has_attachments`, `attachments`, `latest_message_identifier`, `snippet`, `from`, `list_unsubscribe`, and `reply_to`; `account` appears only when several accounts are configured. `from` is the newest message's sender, `list_unsubscribe` is true when that message carries the header, and `reply_to` appears only when it differs from the sender: enough to judge spam without opening the thread. `message_count` is the whole thread, as `mail_get_thread` counts it; `mailbox_message_count` appears only when fewer of its messages are in the one listed mailbox. `unread_count` counts unread messages in the listed mailbox; with `all`, `everywhere`, or `attachment_kind` it counts the whole thread, and the card adds `mailboxes`. `limit` defaults to 25 (maximum 100, or 200 with `compact`). The response carries `total`, and `next_offset` while more remain.

Threads follow `References` and `In-Reply-To` first. A reply whose chain names no cached message also joins the newest thread with the same normalized subject and a shared participant other than the account's own addresses, when that thread's newest message is within 90 days. A message that is not a reply never joins by subject. When a message links two threads they merge into the older one, and the identifier of the thread merged away keeps resolving to the survivor; thread identifiers are never reused. A thread's messages and whole-thread counts leave out a draft whose only copies are in Trash; listing the trash mailbox still shows it. `participants` lists a thread's distinct senders, newest first; a sender is a display name plus an address, so several people who post through one group address are all listed.

Gmail is detected by the `X-GM-EXT-1` capability after login, and the cache remembers it. On Gmail:

- A message's identity is its Gmail message id (`X-GM-MSGID`) and its thread is Gmail's own conversation (`X-GM-THRID`); header threading is not used, so threads match what Gmail shows.
- Labels are mailboxes. A message with several labels is one message, with one `message_identifier`, in several mailboxes, and a parent label's `total` does not include its children. Once All Mail is listed, each label is synced with a light fetch that maps its messages onto the ones already known.
- `mail_list_mailboxes` leaves out the Starred and Important views and the bare `[Gmail]` container. Starred is each message's `flagged` state. All Mail has role `all_mail`; Gmail has no archive mailbox.
- `archive` follows `archive_style`. As a `mailbox` to list or search, it means mail in All Mail outside the inbox; a search also leaves out the account's own Sent and Drafts copies. As a move destination, it removes the message from the inbox and the message stays in All Mail with its other labels. Mail already out of the inbox is `unchanged`, and the response adds `archive_meaning`, which says so.
- `mailboxes` on cards, hits, and messages leaves out All Mail unless it is the only place the message is.
- Read and flagged state is one per message across its labels: the server is told once and every cached location takes the change.
- A move to Trash or Spam takes the message out of every other label, so the cache drops its other locations. The `undo` of a delete says that moving out of Trash restores only the destination mailbox, not the labels the message had.
- Gmail files the Sent copy itself. ABridge sends a saved Gmail draft with a fresh `Message-ID` and removes the draft only after confirming the Sent copy (`sent_copy: server`). If confirmation fails, `sent_copy` is `failed` and the draft is kept. `draft_removed: true` requires confirmation that the original draft is gone. Never resend after `status: sent`, even if filing or cleanup failed.
- Gmail's throttling answers (too many simultaneous connections, bandwidth or rate limits) are `throttled`.

Thread cards and search hits share these additions. `attachments` lists up to 5 non-inline files (`attachment_identifier`, `file_name`, `kind`, `file_size`), and `attachments_more` counts the rest. `snippet` is about 300 characters of the newest message's new text, with Markdown removed. Before answering, both tools fetch the bodies that the page's first 25 items lack, within a shared budget of about 6 seconds. An item whose text is still missing has `body_unavailable` true and `body_unavailable_reason` (`not_cached_yet`, `fetch_failed`, or `no_text`), and the response adds `body_unavailable_hint`, which points at `mail_get_message`. `include_body` adds `body`: a compact rendering of the new text with link targets and images removed and a bare URL shown as its host, about 1,200 characters cut at a paragraph or line (`body_truncated` when cut). One response carries about 8,000 body characters; past that, `omitted_bodies` counts the items without a `body` and `omitted_hint` says how to read them. `include_body` is for deciding whether mail needs a reply, with a small `limit`; a recap needs only the snippets, and `mail_get_thread` and `mail_get_message` return the full Markdown with links.

`compact` true returns small cards for scanning many items, such as checking the inbox or junk for spam: about 0.3 KB each against about 0.7 KB for a default thread card, with `limit` up to 200. A compact thread card carries `thread_identifier`, `latest_message_identifier`, `subject`, `from`, `list_unsubscribe`, `reply_to` when it differs from the sender, `last_date`, `unread`, `flagged`, `message_count` when above 1, and `attachment_count`. A compact search hit carries `message_identifier`, `thread_identifier`, `subject`, `from`, `date`, `unread`, `flagged`, and `attachment_count`, without `matches` or `snippet`. Compact items carry no `body`, and no bodies are fetched for them.

`mail_get_thread` returns the thread oldest first with each message in the detail shape. `last` keeps the newest N messages. `message_identifier` with `thread_identifier` returns that one message; `message_identifier` alone reads that message's whole thread. A body that is not cached yet is fetched during the call. One call returns at most 60,000 body characters, and older messages past that are left out. Whenever fewer messages come back than `message_count`, because of `last`, `message_identifier`, or that cut, `omitted_messages` counts the ones left out and `omitted_hint` says how to read them. `mail_get_message` takes a `message_identifier`, or the `thread_identifier` of a thread of one message; a thread of several is `invalid_arguments` and lists its message identifiers. A message with no live location left on the server (a deleted draft, mail expunged elsewhere) is `message_not_found`, even while its cache row waits to be purged, and a thread with no such message left is `thread_not_found`. The message detail shape is the headers (`from`, `to`, `cc`, `bcc`, `reply_to`, `date`), `unread`, `flagged`, `answered`, and `draft`, `mailboxes` (`mailbox`, `role`), `list_unsubscribe`, the Markdown `body`, `has_quoted` and `has_signature`, and attachment cards (`attachment_identifier`, `file_name`, `mime_type`, `file_size`, `kind`, `inline`): inline images in the order the body shows them, then the other files in message part order. An attachment's `file_size` is its decoded size in bytes, exact once the file was fetched and within a few bytes before that. A message whose body cannot be shown has `body_unavailable` and its `snippet` instead.

`unread` and `flagged` are per location, because one message can sit in several mailboxes. A list or search of one mailbox reports that mailbox's copy. Across mailboxes, a message is unread or flagged when any live copy outside Sent, Trash, Junk, and Drafts is; copies in those four count only when they are the only ones.

`mail_get_message` with `format` `headers` fetches the message's full header block from the server. It works before the body is cached and never marks the message read. It returns the message summary keys plus `headers` (one text: folded lines joined, encoded words decoded; at most 256 KiB, `headers_truncated` when cut), `authentication` (`authserv_domain`, `authserv_ids`, and `spf`, `dkim`, and `dmarc`, each `{result, detail}`), `dkim_signatures` (`domain`, `selector`), `return_path`, `message_id`, `reply_to` when it differs from `from`, `received` (hops oldest first: `from`, `by`, `with`, `date`; at most 30), and `mismatches`: plain statements for phishing checks, each present only when true. `authentication` comes from the trusted run only: the topmost `Authentication-Results` header plus the ones directly below it from the same registrable domain (iCloud adds one per check), with each method keeping its first result. The run ends at the first `Received` header or at an `Authentication-Results` header from another domain. Everything below that boundary was in the message when it arrived and can be forged by the sender.

Compose: `mail_create_draft` and `mail_send_message` take the same arguments. `from` is the `From` address: the account's address or one of its `aliases`, bare and case-insensitive; anything else is `from_not_allowed`, whose message lists the allowed addresses, and nothing is saved or sent. With several accounts and no `account`, `from` alone picks the account of a new message. Without `from`, a reply or forward uses the original's `From` when it is the account's address or an alias (a follow-up on one's own message), else the first of them in its To, then Cc, else the address; a new message uses the address. The `From` name is still `sender_name`, the `Message-ID` domain follows the `From` address, and the SMTP login and envelope sender do not change. A reply names `reply_to_message_identifier`, or `reply_to_thread_identifier` to answer that thread's newest message not written by the account. Attachments come from three sources: `attachment_paths` (absolute paths of regular files on the server Mac), `attach_message_identifiers` (whole messages as `.eml` files, exactly as received), and `attach_attachment_identifiers` (files of other messages). One file, and all attachments together, may be at most 18 MiB; a larger set is `attachments_too_large` with the sizes, and nothing is saved or sent. An outgoing message is at most 25 MiB. `mail_create_draft` returns the draft's message summary (with its `from`), `recipients`, and `review_hint`, which tells the agent to show the user the draft and send it only after they approve. `mail_send_draft` and `mail_send_message` return the sent message's summary (its `from` is the address the mail went out as, also when the summary falls back to `subject`), `status` `sent`, `recipients`, `refused`, `sent_copy`, `inbox_copy` when one of the account's own addresses is a recipient, `draft_removed` for a draft, and `server_response`. `mail_delete_draft` returns `{"deleted": "<message_identifier>"}`.

Bulk writes: `mail_update_messages`, `mail_move_messages`, and `mail_delete_messages` select with `message_identifiers` and `thread_identifiers` (a thread stands for all its messages), or with `search`, never both. `search` is an object of `mail_search_messages` arguments and means every message that matches, not a page; it must narrow by more than `mailbox` or `account`. One call takes at most 1000 messages, newest first; past that the response carries `selection_capped`, `remaining`, and `selection_hint`, and the same call takes the next ones. With identifiers the response lists them as `updated`, `moved`, or `deleted`, with `unchanged` (already as asked). With `search` it returns `matched`, a count per outcome, `by_sender` (the top 10 senders) always with `other_senders` (the messages from every other sender, 0 when there are none), `date_range` (`oldest`, `newest`), and `sample` (up to 10 message cards). Failures are always listed one by one in `failed` (`identifier`, `code`, `message`). `undo` reverses only confirmed changes, using the affected message identifiers and original mailbox or flags. When restoring different prior states it groups the operations under `calls`. Pass each call back unchanged, including `source_mailbox` and any opaque `source_copies`; another copy of the message is not a substitute. `dry_run` returns `dry_run` true, `matched`, a `would_be_<outcome>` count, the `message_identifiers` with at least one pending change, the same description, and a `note`, and changes nothing. A `search` that matches nothing is `nothing_matched`. When that `search` used `from` or `to`, the error carries `senders_in_scope`: the most frequent senders of the newest mail in the same scope without those filters, with counts. They are the scope's senders, not matches, and serve to correct the filter. Otherwise the call is an error only when no message was changed or already as asked. `mail_move_messages` creates a missing destination path when `create_mailbox` is true; without it a missing path is `mailbox_not_found`.

A bulk write by `search` keeps its outcome counts when they are 0, so `moved: 0` with `unchanged: 3` reads as nothing to do. `senders_in_scope` counts senders among the newest 2,000 messages of the scope.

### Text as Markdown

Return rich text bodies as Markdown. `notes/markdown.rs` renders Notes headings, `- [ ]` and `- [x]` checklists, numbered/bulleted lists, bold, italic, strikethrough, links, fenced code, and tables. Files and galleries use `[title](attachment:<id>)`; inline hashtags, mentions, and Math results remain text. Attachment cards carry `kind`, saved `text`, `handwriting`, and `description`.

Email is Markdown too; an agent never gets raw HTML or MIME. `abridge_mail_content` picks one rendition of each `multipart/alternative`, flattens layout tables, keeps data tables as Markdown tables and links as `[text](url)`, and summarizes a calendar invite or a delivery status notification as Markdown. `body` is the message's new text. Quoted history and the signature are split off: `has_quoted` and `has_signature` say which exist, and `include_quoted` returns them as `quoted` (Markdown that keeps its own `>` prefixes) and `signature`. An inline image is `![alt](attachment:<attachment_identifier>)`. Compose `body` is Markdown, sent as `multipart/alternative` with a plain part and an HTML part. A reply quotes the original below the new text with `In-Reply-To` and `References` set, and a forward carries the original's text and, unless `include_attachments` is false, its attachments.

Notes create/update `body` is that same Markdown. `notes/markdown_html.rs` turns it into the HTML Notes' scripting interface keeps. A leading `# Title` is the title line. `#` and `##` are stored as bold 24pt and 18pt text with no paragraph style and read back as `#` and `##`. Headings beyond `##` read back as bold. Each blank line between top-level blocks becomes one empty Notes line (`<div><br></div>`), because Notes has no paragraph spacing; leading blank lines and the separators the converter inserts to end a list are not written. Reading a note maps each empty line back to a blank line, so read, edit, and write round-trips the spacing. Notes swallows the first empty line after a table, so a blank line after a table is written as two empty lines. Notes may normalize links: a bare domain gains a trailing slash. Creating `- [ ]` / `- [x]` stores ordinary bullets, not a native checklist, so a later update can replace that text. `notes_update_note` replaces the whole body. Block quotes become plain paragraphs. Fenced code round-trips; inline code reads back as plain text. Tables and a `---` divider round-trip. HTML in the body is converted. The returned note includes warnings naming every converted HTML tag and every removed HTML tag, and headings are stored as bold text and read back as `#` / `##` headings. `[title](attachment:<id>)` does not attach or keep a file. `notes_update_note` returns `body_would_drop_content` when the note is password protected or has a checklist or an attachment other than a table, and the message names each one. With selected folders, it also refuses to overwrite a hidden link or an attachment it cannot verify. It returns `body_unavailable` when the current body is missing, not downloaded, past the inflate limit, or not a note protobuf, including a direct identifier that is still awaiting download. Nothing was changed. The script then refuses with `note_changed` when the live note's modification date is newer than that snapshot or the live attachment count differs. Confirmation waits until `note_data` changes, not the modification date alone. A body that already matches the stored note after Markdown normalization succeeds without waiting. `write_unconfirmed`, including an osascript timeout, means the change may have happened; check before retrying. Notes with files or checklists cannot have their text edited through scripting without losing them, and nothing was changed. `notes_delete_note` adds `deletion` `recently_deleted`. `notes_delete_folder` rechecks the live folder and returns `folder_not_empty` when it holds notes or subfolders. `notes_delete_folder` asks Notes to save the delete, then polls until the row is gone or marked for deletion. If Notes already dropped the folder from scripting (`-1728`), the same save runs. A row that is still listed is `folder_delete_unsaved`.

With **Selected** folders, a link to another note or folder keeps its visible text but omits the destination. `notes_update_note` refuses to replace a body containing one of these links or an attachment it cannot verify (`body_would_drop_content`). Open the note in Notes to edit it without losing content.

Tables immediately following a paragraph or list need no blank line: the parser normalizes that separation before converting the body to Notes HTML. An update that replaces an existing table with text returns a warning.

Vision's Swift serializer bounds cyclic document graphs: it writes a node once per path and stops when the same region and text repeat above it. See `VisionDocumentNodeKey`. `agent_shape::vision_text` and `agent_shape::vision_markdown` assemble that JSON into reading-order text and Markdown. `vision_recognize_text` returns `text`. `vision_recognize_documents` returns `markdown`, plus `detected` when Vision finds dates, phone numbers, links, or barcodes. Per-line boxes and the document structure are included only when `include_geometry` is true. A PDF page is rasterized at twice its point size, or smaller when that would pass 40 million pixels. `vision_recognize_text` splits an image whose height is more than 1.5 times its width into overlapping tiles and returns one observation list in whole-image coordinates. A wide image is not tiled. `vision_recognize_documents` uses that render and is not tiled.

### Fuzzy text search

Use shared `crate::fuzzy` in `rust/abridge_core/src/fuzzy.rs`, backed by `nucleo-matcher`, for local text corpora:

- Space-separated terms must all match; a term may match any field or any line of a long-text field.
- A fuzzy term matches inside one word (a run of letters or digits; a hyphen or apostrophe stays inside the word), so a typo or subsequence cannot jump across words. `^term` is a word prefix and `term$` is a word suffix, including either side of a hyphen or apostrophe.
- `"buy milk"` is one exact phrase (spaces stay; case and accents are ignored). A stray unmatched `"` is stripped. `'exact` is a substring of one word and does not quote spaces (`'pão de queijo'` stays separate terms). `!negate` excludes a match, and `a | b` accepts either alternative. Matching is case-insensitive and accent-insensitive (`acao` matches `ação`).
- Weight fields, match long text per line, and return best-first hits with `score` and `matches: [{field, excerpt}]`. Excerpts mark matched characters with `«»`; omit `matches` when there is no positive match excerpt.

`notes_search_notes` and contacts/events/reminders search `query` use this engine. Apple predicates still perform date, calendar, and completion filtering. With **All** contacts, Apple's `name`, `email_address`, and `phone_number` predicates apply when `query` is absent, and `container_identifier` applies on either path; **Selected** contacts use neither (see below). MapKit uses its own natural-language query, not fuzzy search. A landmark is resolved with `mapkit_search_places` and a region bias (`region` plus `region_priority` `required`); `mapkit_forward_geocode` looks up a street address. A MapKit `region` needs only `center`: Rust fills an omitted or 0 `span` delta with 0.1°, and an omitted or 0 `mapkit_search_nearby` `radius_meters` with 1000, before Swift. `radius_meters` is a radius: Swift's region is twice it across. `mapkit_search_nearby` takes exactly one of `coordinate` or `region`. Every place summary carries `maps_url`, an Apple Maps place link (`place-id` when MapKit has an identifier, else `coordinate` with the name). Some MapKit places have no identifier, and a name search returns them without one too. `mapkit_estimate_travel_time` and `mapkit_calculate_route` take a coordinate or a MapKit `identifier` on each endpoint, and at most one of `departure_date` or `arrival_date`. `name` is a label and does not geocode. A coordinate alone is reverse-geocoded for a name, or the name is omitted instead of `Unknown Location`. Arrival and departure are local wall times with a numeric offset in the endpoint's time zone, or the server Mac's time zone when the place has none (not the caller's). Omitting departure and arrival uses the server Mac's current time. `waypoints` (at most 8) on those two tools are routed in Rust (`mcp/trip.rs`), one Swift call per leg, because MapKit routes one source to one destination: a route leg uses its first route, a departure time (the server Mac's current time when neither date is given) moves forward by each leg's travel time, and an arrival time is routed from the last leg backward. A route with waypoints is one route with `legs`; a travel time adds the legs and lists them in `legs`. Every route and travel-time response carries `maps_url`, an Apple Maps unified directions URL with the stop coordinates, `source-place-id`, `waypoint-place-id`, and `destination-place-id` for stops whose identifier MapKit returned (a caller's identifier that failed to resolve is not echoed), `mode` (omitted for `any`), and `avoid` from the toll and highway preferences. Maps prefers a Place ID over the coordinate, pairs `waypoint-place-id` with waypoints by position, and ignores them when the counts differ, so once any waypoint has an identifier each waypoint gets one (empty when it has none). `mapkit_open_navigation` builds that URL in Rust (looking up an identifier-only stop with `get_place` for its coordinate), and Swift opens it in Maps on the server Mac; the response returns it as `maps_url`. MapKit cannot avoid one named road, and a route's steps can skip roads it stays on. A MapKit place search with no region is biased near this server Mac, not near the caller. `corelocation_get_current_location` is this server Mac's location, not the caller's. Its failures are `location_services_off`, `permission_denied` (denied, restricted, or not determined), or `location_unknown` (no fix or timeout, including kCLErrorDomain error 0, locationUnknown); the message says what to change. Vision tools take exactly one of `image_data` (base64) or `image_path` (an absolute path of a regular file on the server Mac, at most 20 MiB; a symlink is followed when the final target is a regular file). A PDF is accepted by its contents, not its file extension. `page` selects one page (default 1). A PDF result includes `page` and `page_count`. A page past the end is `page_out_of_range`. `page` greater than 1 on an image is `invalid_arguments`. An encrypted or unreadable PDF is an error. `vision_recognize_text` returns `text` in reading order. A PDF page is rasterized at twice its point size, capped at 40 million pixels. An image taller than 1.5:1 is tiled for text recognition only; a wide image is not. Boxes stay in whole-image coordinates. `vision_recognize_documents` returns `markdown` and is not tiled. Boxes and the document structure are included only when `include_geometry` is true. Text recognition turns language detection and language correction on unless the call passes the language fields. Core Location and Vision have no fuzzy query.

With **Selected** contacts, ABridge fetches only the selected cards and matches `name`, `email_address`, and `phone_number` locally (`ContactsSearchSupport.matches`), without Apple's search predicates: every word of `name` must start a word of the card's given, middle, or family name, nickname, or organization, ignoring case and accents; an email address must be the whole address, ignoring case; a phone number must be the whole number, ignoring punctuation. `query` ranks only the selected cards, and `container_identifier` is refused with `invalid_arguments`.

`mail_search_messages` ranks with the same engine over candidates from each account's FTS5 index, which lives inside the encrypted cache (`unicode61` with diacritics removed, 2- and 3-character prefix indexes). `query` covers subject, body text, sender and recipient names and addresses, and attachment file names and text. The weights are subject 32, attachment file name 12, body and attachment text 4, and participants 1, so a word in a sender's name does not crowd out mail about it; `from` filters by sender. Mail ranks more strictly than the other providers (`search_rank.rs`): a plain term shorter than 5 characters must start a word, a longer term keeps typo and subsequence matching, and a term with punctuation inside it, such as a file name or an address, is one exact phrase. A fuzzy pass over the subjects and participants of the newest filtered mail runs only when the full-text pass finds nothing. `sort` is `relevance` (default): best score first, where mail from the last weeks gains up to a fifth, and newer first on a tie. `sort` `newest` orders by date; with a `query`, hits that match in the subject, body, or an attachment come first, and hits that match only a sender or recipient follow. The filters are `account`, `mailbox`, `from`, `to`, `subject`, `after`, `before`, `unread`, `flagged`, `has_attachment`, and `attachment_kind` (the kinds `mail_list_threads` takes). `after` and `before` take `YYYY-MM-DD` (midnight in `time_zone`, else in the server Mac's time zone), an instant with a numeric offset or `Z`, or a wall time together with `time_zone` (an IANA name such as `America/New_York`). A date-time with neither an offset nor `time_zone` is `invalid_arguments`: the server's clock is not the caller's. Filters without `query` list matching mail newest first with `snippet` in place of `score` and `matches`. A search with `from` or `to` that finds nothing carries `senders_in_scope`, as a `nothing_matched` bulk selection does. Trash and junk are left out unless `mailbox` names them; `all` leaves out drafts too, and `everywhere` leaves out nothing. A hit carries `message_identifier`, `thread_identifier`, `subject`, `from`, `date`, `unread`, `flagged`, `has_attachments`, `attachments`, `score`, and up to 3 `matches`; `mailboxes` (`mailbox`, `role`; the inbox first) appears unless the search names one mailbox, and `account` only when several accounts are configured. A match's `field` is `subject`, `from`, `to`, `body`, or `attachment: <file_name>`, and an attachment match adds `attachment_identifier`. `limit` defaults to 20 (maximum 100, or 200 with `compact`); the response carries `total`, and `next_offset` while more remain. The total and remaining pages include matches beyond the first 500 candidates. Attachment file names are indexed when a message's headers sync, from its BODYSTRUCTURE. Attachment text is indexed once the attachment's bytes are cached: with the body for a message of up to 2 MiB, otherwise after `mail_get_attachment` first reads it.

`abridge_search_items` uses the same engine across notes, reminders, events, mail, and Messages (`stores`: `notes`, `reminders`, `events`, `mail`, `messages`), then merges by score. It searches only the enabled stores. A failing store is reported in `store_errors` and does not drop the others; `store_notes` (`[{"store", "note"}]`) carries what a store's results may be missing: mail's `sync_note`, and the messages `names_note` when contact names were not available. Its event date window is the `eventkit_events_search_events` window. An event item's `start_date` is the `occurrence_date` to pass to get, update, and delete, shaped like other event times: local wall time with a numeric offset in the event's time zone, or the server Mac's when the event has none; all-day `YYYY-MM-DD` with `is_all_day`. A mail item carries `message_identifier`, `title` (the subject), `from` (the first sender), `date`, `thread_identifier`, `mailbox` (the first of the hit's mailboxes), and `attachment_count` when the message has files. A messages item carries `message_identifier`, `chat_identifier` (pass it to `messages_list_messages`), `chat` (the chat's name, when it has one), `from` (the sender's contact name when contact names are available, else the handle) or `from_me`, `date`, and `attachment_count` when the message has files. `limit` defaults to 20 (maximum 100). `offset` skips that many merged hits (default 0). Each store is read through its top `offset + limit` candidates so the next page continues that ranking.

Notes caches an in-memory text index until `NoteStore.sqlite` or `NoteStore.sqlite-wal` changes size or modification time. A build publishes only when that stamp is unchanged from before the snapshot was loaded, and an older build does not replace a newer entry. Notes search defaults to 20 hits (maximum 100); contacts/events/reminders fuzzy queries default to 50 (maximum 200). `offset` pages the ranked results.

Notes indexes locally available document text as well as text Notes has saved. Search excerpts are the matched line plus up to two surrounding lines, capped at 600 characters, with the match inside `«»`. One match per attachment and per body field; terms on different lines are joined inside that cap. A match on attachment text includes `attachment_identifier`, `attachment_title`, and `kind`, plus `page_count` for a scan or pdf when the count is known. Each hit includes `attachments` (`identifier`, `title`, `kind`, `page_count` when known) in body order, top-level only, omitted when the note has none. PDF extraction repairs letter-spaced lines from the PDF's encoded text strings only when their non-whitespace text agrees exactly. Search or list returns note identifiers. `notes_get_note` returns the body. When a search match names an attachment, call `notes_get_attachment` directly.

`messages_search_messages` uses this engine over message text, from an in-memory index of every message with text. Tapbacks, group events, unsent messages, and messages without text are not indexed, and neither is attachment text. The index is cached until `chat.db` or `chat.db-wal` changes size or modification time, with the publishing rule Notes uses, and hits are shaped from a fresh snapshot. `query` is required. `chat_name` or `chat_identifier` limits the search to one chat, or to one person's chats, as on `messages_list_messages`, and the filters are the ones that tool takes: `after`, `before`, `from`, `from_me`, `attachment_kind`, and `file_available`. The response is `{hits, total, next_offset, names_note}`, where `total` counts every hit. Hits come best first, newest first among equal scores. `limit` defaults to 20 (maximum 100) and `offset` skips hits. A hit is the message shape plus `chat {chat_identifier, name, kind}`, `score`, and one `matches` entry with `field` `text`. Its excerpt marks every matched term with `«»`: the whole message when it is at most 600 characters, else 600 characters starting up to 300 before the first match.

### Binary content and renditions

Shared image formats, size limits, and JPEG rendering live in `rust/abridge_core/src/rendition.rs`.

- Return JPEG/PNG/GIF/WebP as MCP `image` content when its base64 is at most 5 MB (5 × 1024 × 1024 bytes). Other files use embedded `resource` content with a base64 `blob`.
- For incompatible image formats or images over that base64 limit, use `/usr/bin/sips` with a timeout to re-encode to JPEG at quality 80. Try long edges of 2048, 1568, 1024, then 768 pixels until the image fits. `sips` writes into a new private directory (mode 0700, unpredictable name) that is removed when the rendition finishes.
- A successful rendition replaces the original bytes and does not use the 20 MiB raw-file cap. The JSON sets `rendition` to `jpeg` for a scaled photo and `jpeg_page` for a rendered PDF page. A PDF page other than the first is copied into a one-page PDF with `lopdf` before `sips` renders it, and the JSON carries `page` and `page_count`. If no rendition fits, return the original image as an embedded resource within that cap. `notes_get_attachment` with `format` `original` does not inline the file: it copies it to `$TMPDIR/abridge-attachments/notes-<attachment identifier>/<file name>` (directory 0700, file 0600, entries older than 24 hours removed). The export root is rejected when it is a symlink or not a directory, and cleanup and the copy do not follow symlinks. The call returns `file_path` for that copy. There is no size cap and no blob.
- Contact photos follow the JSON of get/write results as content items; list/search never carry image bytes. If a photo cannot be rendered and exceeds the resource cap, omit the photo content while returning the contact detail.
- `notes_get_attachment` reads `Accounts/<account>/Media/...`, `Accounts/<account>/FallbackPDFs/...`, or `Accounts/<account>/FallbackImages/...` beside the store. `format` defaults to `markdown`: JSON only, with `content` set to Markdown and `format` set to `markdown`. `content` is paged with `max_characters` (default 15000, at most 100000) and `offset` (a Unicode-character offset); a cut page sets `content_truncated` and `next_offset`. `source_path` is the absolute Media, FallbackPDF, or FallbackImage path when the file is on disk. `file_size` is the size of the file on disk when that file is present, and the size Notes stored otherwise. `notes_get_note` uses the same rule. The MIME type comes from the file header (JPEG, PNG, GIF, WebP, HEIF/HEIC, PDF, TIFF, QuickTime/MP4), with the extension only as a fallback. Markdown and image do not copy it. Documents (PDF, Word, PowerPoint, Excel, OpenDocument, RTF, EPUB, CSV) are converted with `anydoc`. A file larger than 50 MiB is not read (`extraction_too_large`, no text), including for search indexing. Unsupported video, audio, and other non-document types are recognized from the UTI, extension, and a short header and are not read in full. A text PDF stays an `anydoc` conversion (`text_source` `document`). Saved text is instant and is the default for a scan, an image-only PDF (`anydoc` `NeedsOcr`), a Paper scan (`com.apple.paper.doc.scan`, `com.apple.paper.doc.pdf`), a photo, or a drawing when Notes has it; it may be partial or garbled on tall scans. When nothing is saved and Vision is enabled, Vision runs. `text_source` `saved` never runs Vision. `text_source` `vision` reads each page fresh (slower; the first call can take up to a minute while macOS loads text recognition) and does not fall back to saved text (`vision_unavailable` when Vision is disabled, `vision_failed` when Vision returns nothing): a scan or image-only PDF sends each page as a one-page PDF, and a photo or drawing sends the original file when it is at most 20 MiB, otherwise a JPEG rendition. More than one page comes back as `## Page N` sections. At most 20 pages are read per call; `pages_truncated` and `next_page` say when pages remain. Every markdown response names `text_source` (`saved`, `vision`, `document`, `table`, or `gallery`), plus `kind` and `page_count` for a scan or pdf when known. `page` on markdown reads that one page with Vision; `text_source` `saved` together with `page` is `invalid_arguments`, as is `text_source` on `format` `image` or `original`. `page` is checked like `format` `image`. `notes_get_note` keeps the saved text on each card. Photos and drawings with no saved text say the image is available with `format` `image`. A gallery lists its pages (`text_source` `gallery`); a table is its Markdown (`text_source` `table`). `format` `image` returns a viewable JPEG (photo/drawing rendition, or page 1 of a PDF or scan) and omits saved text. `format` `original` returns JSON only: `file_path` is the temp copy and `source_path` is the Notes file. Missing downloads, locked files, encrypted documents, and attachments with nothing to read return typed errors.
- `messages_get_attachment` reads the file Messages keeps for the attachment. An unknown identifier is `attachment_not_found`; a missing, linked or out-of-directory file is `attachment_file_unavailable` as described above. A message's attachment card marks such a file with `file_unavailable`, and `file_available` true on a list or search leaves those messages out, so the caller can avoid the failing call. `format` and `text_source` follow the `notes_get_attachment` rules, except that Messages saves no text. `markdown` (default) is JSON only: the text of a document or PDF through `anydoc`, or of a text file (`text_source` `document`), or Vision for a photo or an image-only PDF (`vision`), paged with `max_characters` (default 15000, at most 100000) and `offset`. `text_source` `saved` never calls Vision; `vision` and `page` never fall back (`vision_unavailable`, `vision_failed`) and apply only to an image or a PDF; with neither, Vision runs only when nothing can be read and the Vision provider is enabled. Audio, video, and files with no readable text return a hint in `content` that points at `format` `image` or `original`. A file over 50 MiB is not read (`extraction_too_large`), an encrypted document is `attachment_encrypted`, and one that cannot be converted is `attachment_unreadable`. `image` returns a photo as it is or as a JPEG rendition, or one `page` of a PDF as a JPEG (default 1; `page_out_of_range`, `page_unrendered`); another kind of file is `attachment_not_viewable`, and an image over 20 MiB that no rendition fits is `attachment_too_large`. `original` copies the file to the private export directory, returns `file_path`, and also sends it as an embedded `resource` when it is at most 20 MiB; a failed copy is `export_failed`. Every response carries `attachment_identifier`, `message_identifier`, `file_name`, `mime_type` (the type Messages recorded, else the one read from the file), `file_size`, `kind`, and `format`.
- `mail_get_attachment` reads the attachment from the cache, fetching it from the server and caching it on first use; an attachment over 32 MiB is not fetched (`message_too_large`). `format` and `text_source` follow the `notes_get_attachment` rules. `markdown` (default) is JSON only: the text of a document or PDF through `anydoc`, or of a text part (`text_source` `document`), a nested message rendered as a message (`message`), or Vision for a photo or an image-only PDF (`vision`), paged with `max_characters` (default 15000, at most 100000) and `offset`. `text_source` `saved` never calls Vision; `vision` and `page` never fall back; with neither, Vision runs only when nothing can be extracted and the Vision provider is enabled. `image` returns a viewable image, or one `page` of a PDF as a JPEG. `original` writes the file to the export directory, returns `file_path`, and also sends it as an embedded `resource` when it is at most 20 MiB.
- `mail_get_message` with `format` `eml` (the raw source), `html` (the sanitized self-contained page), or `pdf` (that page printed by the `webkit` bridge provider) writes a file and returns `message_identifier`, `kind`, `mime_type`, `file_path`, `file_uri`, and `file_size`, never the bytes. `remote_images` applies to `pdf` only. The file name is the subject with path separators and control characters removed, at most 80 characters, or `message`. A message over 50 MiB is not exported. A failed write is `export_failed`, and a failed print `pdf_render_failed`. Export paths, modes, and expiry: § Mail security.
- `mail_export_messages` writes many messages into a new folder. It selects like the bulk writes (identifiers, or `search`), at most 1000 messages a call, oldest first unless `order` is `newest`; past that it returns `selection_capped`, `remaining`, and `selection_hint`. `format` `eml` (default) writes one `.eml` per message exactly as received. `format` `pdf` prints the sanitized pages: one combined PDF with each message on a new page under a header block (`combine`, default true), or one PDF per message. `include_attachments` also saves each message's files under `attachments/NNN/`, at most 50 per message. `archive` `zip` also writes one `.zip` of the export. Files are named `NNN - YYYY-MM-DD - sender - subject.<ext>`; a long name is cut at a word boundary and marked with an ellipsis character. `index.md` lists number, date, sender, subject, `message_identifier`, and file, with a Pages column when page numbers are known and an Attachments column when attachment files were saved. Every time an export shows (PDF header, index, file names) is in one zone with its UTC offset: `time_zone`, else the `search` object's `time_zone`, else the server Mac's. The header of a single-message `html` or `pdf` from `mail_get_message` uses the server Mac's zone. The export is capped at 500 MiB: an estimate from the message sizes is checked before anything is written (`export_too_large`), and messages past the cap during the run go to `skipped`. The response carries `export_directory`, `format`, `message_count`, `files` (`path`, `kind`, `file_size`, `message_identifier`, and `page_count` for a PDF; the first 50, with `files_more` and `files_hint` when more), `total_size`, `index_path`, `archive_path`, `matched`, and `skipped` (`message_identifier`, `code`, `message`) for messages that failed while the rest were exported. For a combined PDF of up to 100 messages, its `files` entry adds `sections` (`message_identifier`, `subject`, `start_page`, `page_count`; the first 50, with `sections_more`); above 100 messages, page numbers are left out and `notes` says so. `attachment_paths` (the zip, or up to 10 files) and `send_hint` say how to mail the export, `expires_hint` marks an export in the private directory, and `notes` reports a merge, index, or zip problem. Nothing is written for `invalid_arguments`, `nothing_to_export`, `export_too_large`, `invalid_destination`, or `destination_exists`. Destination rules: § Mail security.

---

## Commit and PR hygiene

- Small, focused PRs with reviewable diffs.
- Run `just test-swift` or `just test-all` before opening a PR. Use rust recipes only when `rust/Cargo.toml` exists.
- Do not commit generated artifacts that are reproducible from `just build-rust` (PR 2+) unless the repo already tracks them by policy.
- Tracked docs: `docs/conventions.md`, `docs/prd.md`, `docs/architecture-bootstrap-guide.md`. Other paths under `docs/` (plans, specs, reviews) stay local via `.gitignore`.