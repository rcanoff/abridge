# SwiftUI Shell + Rust Core + Embedded MCP HTTP Server — Architecture & Bootstrap Guide

A reusable pattern for macOS apps: one long-running native app process, a thin SwiftUI shell for views and platform integration, a Rust core library linked into the app through UniFFI, and a Rust-owned embedded MCP/HTTP server started by the app. Use this guide to bootstrap new projects from scratch.

This document is generic. It does not describe any specific product domain, persistence layer, cloud sync, or protocol implementation.

---

## 1. Overview

### One-process model

```
┌─────────────────────────────────────────────────────────────────────┐
│  ABridge.app                                                   │
│                                                                     │
│  ┌───────────────────────────────────────────────────────────────┐  │
│  │ SwiftUI Shell                                                 │  │
│  │ - App lifecycle, menu bar, settings, status UI                │  │
│  │ - @Observable stores (UI state only)                          │  │
│  │ - Permission prompts, launch at login, Keychain               │  │
│  │ - Thin provider adapters for Apple-only frameworks            │  │
│  └─────────────────────────────┬─────────────────────────────────┘  │
│                                │ UniFFI                            │
│  ┌─────────────────────────────▼─────────────────────────────────┐  │
│  │ Rust Core                                                     │  │
│  │ - MCP server, HTTP transport, auth, routing                   │  │
│  │ - Provider registry, schemas, config validation               │  │
│  │ - Logging, diagnostics, typed errors, tests                   │  │
│  └─────────────────────────────┬─────────────────────────────────┘  │
│                                │ callback_interface               │
│  ┌─────────────────────────────▼─────────────────────────────────┐  │
│  │ Swift Provider Bridge                                         │  │
│  │ - Dispatch by provider + operation                            │  │
│  │ - Call Apple frameworks through thin adapters                 │  │
│  └─────────────────────────────┬─────────────────────────────────┘  │
│                                │ native framework APIs            │
│  ┌─────────────────────────────▼─────────────────────────────────┐  │
│  │ Apple Frameworks                                              │  │
│  │ - EventKit, MapKit, Contacts, HealthKit, PhotoKit, ...        │  │
│  └───────────────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────────┘
                                  │ HTTP on localhost
                                  ▼
                        MCP client → http://127.0.0.1:<port>/mcp
```

### Request flow

```
MCP client
  → http://127.0.0.1:<port>/mcp
    → Rust embedded server
      → Rust provider registry/router
        → Swift provider adapter via UniFFI callback
          → Apple framework
```

In ABridge, responses flow from the Swift payload through Rust `agent_shape` in `mcp/mod.rs` to the client. Swift adapters serialize framework objects; Rust selects summaries/details, omits internals, ranks local text, and separates binary content. Rust-native Notes, Messages, and Mail bypass Swift for their own data and shape responses directly in `notes/shape.rs`, `messages/shape.rs`, and `mail/tools/shape.rs`; diagnostics also stays in Rust. See `docs/conventions.md` § JSON and payloads.

### Responsibility split

| Layer | Owns | Does not own |
|-------|------|--------------|
| **SwiftUI shell** | UI, menu bar, app lifecycle, permission prompts, launch at login, Keychain access, Apple framework calls | MCP transport, routing, auth, business rules |
| **Swift services** | Startup/shutdown wiring, generated binding integration, error display mapping, provider status presentation | Core logic, server internals, request validation |
| **Swift providers** | Thin translation layer over Apple frameworks | Business logic, auth, cross-provider orchestration |
| **Rust core** | MCP server, HTTP transport, auth, config validation, routing, provider registry, schemas, diagnostics, logging, typed errors, tests; in ABridge also mail sync, the encrypted mail cache, and email conversion | SwiftUI, AppKit, permission prompts, Keychain, direct Apple API calls |

### Core rules for this template

- Swift owns UI, menu bar, app lifecycle, permission prompts, launch at login, and Apple framework calls.
- Rust owns MCP server, HTTP transport, auth, config validation, routing, provider registry, schemas, logging, diagnostics, typed errors, and tests.
- Swift providers are thin adapters over Apple frameworks.
- The system of record stays outside the app: Apple frameworks and apps for Apple data, and each account's server for mail.
- No business logic in Swift providers.
- No application-specific assumptions.
- No remote access by default.
- Bind to `127.0.0.1` by default.
- Bearer token auth for MCP HTTP.
- Secrets are stored in Keychain on the Swift side (the bearer token, and each mail account's password and cache key); Rust receives them at runtime.
- Use UniFFI proc-macro mode only. No UDL files.
- Generated Swift bindings are never edited manually.

### Explicit non-goals for this template

- Cross-machine remote access by default
- A standalone stdio MCP binary as the primary architecture
- Product-specific domain models
- Persistence implementation details beyond config/token boundaries
- Cloud sync, background daemons, or distributed coordination
- iOS / iPadOS targets

### Why this process model

The app, embedded server, and provider bridge share one runtime boundary: the macOS app process. That removes the primary friction of a separate MCP binary:

- No extra process to install, spawn, monitor, or version independently
- No stdio transport as the control plane
- No duplicated config/auth state between Swift and Rust
- Direct Rust-to-Swift provider callbacks without ad hoc IPC

The result is a clean split: Swift owns platform integration, Rust owns the server.

---

## 2. Repository layout

Target structure for a new project named `ABridge`:

```text
ABridge/
├── ABridge/
│   ├── ABridgeApp.swift
│   ├── Models/
│   ├── Services/
│   │   ├── abridge_core.swift   # GENERATED — do not edit
│   │   ├── CoreService.swift
│   │   ├── ServerService.swift
│   │   └── KeychainService.swift
│   ├── Providers/
│   │   ├── EventKit/
│   │   ├── MapKit/
│   │   ├── Contacts/
│   │   ├── HealthKit/
│   │   └── PhotoKit/
│   └── Views/
├── ABridgeTests/
├── ABridgeCore/
├── rust/
│   ├── Cargo.toml
│   ├── rustfmt.toml
│   ├── build.rs
│   ├── build-macos.sh
│   ├── uniffi-bindgen.rs
│   └── abridge_core/
│       └── src/
│           ├── lib.rs
│           ├── error.rs
│           ├── config.rs
│           ├── auth.rs
│           ├── server.rs
│           ├── mcp.rs
│           ├── providers.rs
│           ├── diagnostics.rs
│           └── logging.rs
├── justfile
└── docs/
    └── architecture-bootstrap-guide.md
```

### Generated vs hand-written

| Path | Edit? | Regenerate how |
|------|-------|----------------|
| `ABridgeCore/` | Never | `just build-rust` |
| `ABridge/Services/abridge_core.swift` | Never | Copy from `ABridgeCore/Sources/` after build |
| `ABridge/Services/*Service.swift` | Yes | Hand-written wrappers |
| `ABridge/Providers/` | Yes | Thin adapters over Apple frameworks |
| `rust/abridge_core/src/` | Yes | Source of truth for the embedded server and FFI API |

### Module boundaries

| Rust module | Responsibility |
|-------------|----------------|
| `lib.rs` | Public UniFFI surface and exports |
| `error.rs` | Typed errors exposed through UniFFI |
| `config.rs` | Config types and validation rules |
| `auth.rs` | Bearer token parsing and request auth |
| `server.rs` | Server lifecycle and `ServerHandle` |
| `mcp.rs` | MCP HTTP handlers, schemas, protocol glue |
| `providers.rs` | Provider registry, router, bridge request/response mapping |
| `diagnostics.rs` | Health/status models and service diagnostics |
| `logging.rs` | `tracing` initialization |

---

## 3. Bootstrap steps

### Prerequisites

- macOS 26+
- Xcode 26+
- Swift 6.0+ (project `SWIFT_VERSION` in `project.yml`)
- Stable Rust 1.100.1+ (edition 2024)
- `just` (recommended task runner)

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo install just
rustup target add aarch64-apple-darwin
```

### Step 1 — Create the Rust workspace

`rust/Cargo.toml`:

```toml
[workspace]
members = ["abridge_core", "abridge_mail_content", "abridge_mail_net", "abridge_mail_store", "abridge_remote"]
resolver = "2"

[workspace.package]
edition = "2024"
rust-version = "1.100.1"
```

`rust/abridge_core/Cargo.toml`:

```toml
[package]
name = "abridge_core"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[lib]
crate-type = ["lib", "staticlib"]
name = "abridge_core"

[dependencies]
uniffi = { version = "0.31", features = ["cli"] }
thiserror = "2"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "net"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
axum = "0.8"
http = "1"

[build-dependencies]
uniffi = { version = "0.31", features = ["build"] }

[[bin]]
name = "uniffi-bindgen"
path = "../uniffi-bindgen.rs"

[profile.release]
lto = true
codegen-units = 1
opt-level = "z"
strip = true
```

`rust/rustfmt.toml`:

```toml
max_width = 120
tab_spaces = 2
```

`rust/build.rs`:

```rust
fn main() {
  // Proc-macro UniFFI mode: no UDL scaffolding generation.
}
```

`rust/uniffi-bindgen.rs`:

```rust
fn main() {
  uniffi::uniffi_bindgen_main()
}
```

### Step 2 — Define the Rust FFI surface

The app should start and stop the embedded server through a small exported API. Swift should not know the internals of the HTTP stack.

`rust/abridge_core/src/lib.rs`:

```rust
mod auth;
mod config;
mod diagnostics;
mod error;
mod logging;
mod mcp;
mod providers;
mod server;

pub use config::{ProviderConfig, ProviderRequest, ProviderResponse, ServerConfig};
pub use diagnostics::ServerStatus;
pub use error::CoreError;
pub use providers::ProviderBridge;
pub use server::ServerHandle;

#[uniffi::export]
pub fn init_logging() {
  logging::init_logging();
}

#[uniffi::export]
pub fn create_server(
  config: ServerConfig,
  provider: Box<dyn ProviderBridge>,
) -> Result<std::sync::Arc<ServerHandle>, CoreError> {
  server::create_server(config, provider)
}

#[uniffi::export]
pub fn start_server(handle: std::sync::Arc<ServerHandle>) -> Result<(), CoreError> {
  handle.start()
}

#[uniffi::export]
pub fn stop_server(handle: std::sync::Arc<ServerHandle>) -> Result<(), CoreError> {
  handle.stop()
}

#[uniffi::export]
pub fn server_status(handle: std::sync::Arc<ServerHandle>) -> ServerStatus {
  handle.status()
}

uniffi::setup_scaffolding!();
```

#### UniFFI type cheat sheet

| Rust attribute | Use for |
|----------------|---------|
| `#[derive(uniffi::Record)]` | Structs passed by value |
| `#[derive(uniffi::Enum)]` | Simple enums |
| `#[derive(uniffi::Error)]` | Error enums with `thiserror` |
| `#[derive(uniffi::Object)]` | Stateful objects such as `ServerHandle` |
| `#[uniffi::export] impl` | Methods on UniFFI objects |
| `#[uniffi::export(callback_interface)]` | Swift callback interfaces implemented on the Swift side |
| `#[uniffi::export] pub fn` | Stateless exported functions |

Rules:

- Proc-macro mode only. No UDL files.
- Re-export the public FFI API from `lib.rs`.
- Never `unwrap()` / `expect()` on paths reachable from UniFFI. Panics abort the app.

### Step 3 — Add config, provider, and status records

The embedded server needs a concrete runtime configuration and a single callback entry point for platform providers.

`rust/abridge_core/src/config.rs`:

```rust
#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderConfig {
  pub name: String,
  pub enabled: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ServerConfig {
  pub host: String,
  pub port: u16,
  pub bearer_token: String,
  pub enabled_providers: Vec<ProviderConfig>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderRequest {
  pub provider: String,
  pub operation: String,
  pub payload_json: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderResponse {
  pub ok: bool,
  pub payload_json: String,
  pub error_json: Option<String>,
}
```

`rust/abridge_core/src/diagnostics.rs`:

```rust
#[derive(Debug, Clone, uniffi::Record)]
pub struct ProviderStatus {
  pub name: String,
  pub enabled: bool,
  pub healthy: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ServerStatus {
  pub running: bool,
  pub bound_host: String,
  pub bound_port: u16,
  pub provider_statuses: Vec<ProviderStatus>,
  pub last_error: Option<String>,
}
```

Validation guidance:

- Default host: `127.0.0.1`
- Default port: app-defined, but document one stable development default such as `3020`
- Field validation rules: see **§5 Config model → Validation matrix** (canonical contract for `validate_config()`)

### Step 4 — Define the provider callback interface

Swift implements the provider bridge; Rust owns routing and calls into Swift only when platform APIs are required.

`rust/abridge_core/src/providers.rs`:

```rust
use crate::config::{ProviderRequest, ProviderResponse};

#[uniffi::export(callback_interface)]
pub trait ProviderBridge: Send + Sync {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse;
}
```

Design rules:

- Rust selects the provider and operation.
- Swift receives a normalized request envelope.
- Swift returns serialized payload/error JSON.
- Swift providers should not interpret auth, config, or cross-provider policy.

### Step 5 — Implement `ServerHandle`

The embedded server should be represented as a stateful Rust object with explicit lifecycle methods. Swift gets a handle, starts it, reads status, and stops it.

`rust/abridge_core/src/server.rs`:

```rust
use std::sync::{Arc, Mutex};

use crate::{
  config::ServerConfig,
  diagnostics::ServerStatus,
  error::CoreError,
  providers::ProviderBridge,
};

#[derive(uniffi::Object)]
pub struct ServerHandle {
  inner: Mutex<ServerInner>,
}

struct ServerInner {
  config: ServerConfig,
  provider: Arc<dyn ProviderBridge>,
  status: ServerStatus,
}

pub fn create_server(
  config: ServerConfig,
  provider: Box<dyn ProviderBridge>,
) -> Result<Arc<ServerHandle>, CoreError> {
  validate_config(&config)?;

  Ok(Arc::new(ServerHandle {
    inner: Mutex::new(ServerInner {
      status: ServerStatus {
        running: false,
        bound_host: config.host.clone(),
        bound_port: config.port,
        provider_statuses: Vec::new(),
        last_error: None,
      },
      config,
      provider: Arc::from(provider),
    }),
  }))
}

#[uniffi::export]
impl ServerHandle {
  pub fn start(&self) -> Result<(), CoreError> {
    // Bind listener, start runtime task, mark running.
    Ok(())
  }

  pub fn stop(&self) -> Result<(), CoreError> {
    // Trigger graceful shutdown and mark stopped.
    Ok(())
  }

  pub fn status(&self) -> ServerStatus {
    match self.inner.lock() {
      Ok(inner) => inner.status.clone(),
      Err(_) => ServerStatus {
        running: false,
        bound_host: String::new(),
        bound_port: 0,
        provider_statuses: Vec::new(),
        last_error: Some("server state unavailable".into()),
      },
    }
  }
}
```

Implementation guidance:

- `create_server()` validates config and constructs the runtime state, but does not bind the port.
- `start()` binds the listener and starts the long-running HTTP task.
- `stop()` performs graceful shutdown and releases the port.
- `status()` must be safe to call before start, while running, and after stop.
- If host/port/token/provider or mail account configuration changes, stop the old server and create a new handle rather than mutating a live one in place.

### Step 6 — Build macOS static library and generate Swift bindings

`rust/build-macos.sh`:

```bash
#!/bin/bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
OUTPUT_DIR="$PROJECT_DIR/ABridgeCore"
XCFRAMEWORK_DIR="$OUTPUT_DIR/abridge_core.xcframework"

cd "$SCRIPT_DIR"

ARM64_LIB="target/aarch64-apple-darwin/release/libabridge_core.a"

echo "Building macOS arm64..."
cargo build --release -p abridge_core --target aarch64-apple-darwin

mkdir -p "$OUTPUT_DIR/Sources"
mkdir -p "$OUTPUT_DIR/Headers"

MACOS_LIB_DIR="$OUTPUT_DIR/lib-macos-arm64"
mkdir -p "$MACOS_LIB_DIR"
cp "$ARM64_LIB" "$MACOS_LIB_DIR/libabridge_core.a"

echo "Generating Swift bindings..."
cargo run --release -p abridge_core --bin uniffi-bindgen generate \
  --library "$ARM64_LIB" \
  --language swift \
  --out-dir "$OUTPUT_DIR/Sources"

if [ -f "$OUTPUT_DIR/Sources/abridge_coreFFI.h" ]; then
  mv "$OUTPUT_DIR/Sources/abridge_coreFFI.h" "$OUTPUT_DIR/Headers/"
fi

cat > "$OUTPUT_DIR/Headers/module.modulemap" << 'EOF'
module abridge_coreFFI {
    header "abridge_coreFFI.h"
    export *
}
EOF

rm -rf "$XCFRAMEWORK_DIR"
xcodebuild -create-xcframework \
  -library "$MACOS_LIB_DIR/libabridge_core.a" \
  -headers "$OUTPUT_DIR/Headers" \
  -output "$XCFRAMEWORK_DIR"

rm -rf "$MACOS_LIB_DIR" "$OUTPUT_DIR/Headers"

cp "$OUTPUT_DIR/Sources/abridge_core.swift" \
  "$PROJECT_DIR/ABridge/Services/abridge_core.swift"

echo "Done: $XCFRAMEWORK_DIR"
```

```sh
chmod +x rust/build-macos.sh
just build-rust
```

### Step 7 — Create the Xcode macOS app

1. Create a new macOS App project in Xcode with SwiftUI and Swift 6.
2. Add `ABridgeCore/abridge_core.xcframework` to the app target.
3. Add `ABridge/Services/abridge_core.swift` to the app target.
4. Enable strict concurrency checks.
5. Keep generated bindings separate from hand-written services.

Minimum file structure:

```text
ABridge/
  ABridgeApp.swift
  Models/AppStore.swift
  Models/ServerSettings.swift
  Services/CoreService.swift
  Services/ServerService.swift
  Services/KeychainService.swift
  Providers/EventKit/EventKitProvider.swift
  Providers/MapKit/MapKitProvider.swift
  Views/SettingsView.swift
```

### Step 8 — Swift startup and shutdown wiring

Swift owns the app lifecycle and should explicitly start and stop the Rust server.

`ABridge/Services/ServerService.swift`:

```swift
import Foundation

@MainActor
final class ServerService {
    private var handle: ServerHandle?
    private let keychain = KeychainService()
    private let providerBridge = AppleProviderBridge()

    func start(settings: ServerSettings) throws {
        initLogging()

        let token = try keychain.loadOrCreateBearerToken()
        let config = ServerConfig(
            host: settings.host,
            port: settings.port,
            bearerToken: token,
            enabledProviders: settings.enabledProviders.map {
                ProviderConfig(name: $0.name, enabled: $0.enabled)
            }
        )

        let handle = try createServer(config: config, provider: providerBridge)
        try startServer(handle: handle)
        self.handle = handle
    }

    func stop() throws {
        guard let handle else { return }
        try stopServer(handle: handle)
        self.handle = nil
    }

    func status() -> ServerStatus? {
        guard let handle else { return nil }
        return serverStatus(handle: handle)
    }
}
```

`ABridge/ABridgeApp.swift`:

```swift
import SwiftUI

@main
struct ABridgeApp: App {
    @State private var store = AppStore()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environment(store)
                .task {
                    await store.startServerIfNeeded()
                }
        }
    }
}
```

Lifecycle rules:

- Start the Rust server during app startup after config/token resolution.
- Stop the Rust server during orderly app shutdown.
- Restart the Rust server when host or port changes.
- Recreate the server handle when bearer token, enabled providers, or mail accounts change.
- Surface startup failure as a user-visible error message in SwiftUI.

### Step 9 — Keychain token handling

Swift should own secure storage. Rust receives the bearer token only at runtime through `ServerConfig`.

`ABridge/Services/KeychainService.swift`:

```swift
import Foundation
import Security

struct KeychainService {
    func loadOrCreateBearerToken() throws -> String {
        if let existing = try loadBearerToken() {
            return existing
        }

        let token = UUID().uuidString.replacingOccurrences(of: "-", with: "")
        try saveBearerToken(token)
        return token
    }

    private func loadBearerToken() throws -> String? {
        // Query the Keychain item for this app and return nil if it does not exist yet.
        return nil
    }

    private func saveBearerToken(_ token: String) throws {
        // Insert or update the Keychain item used for local MCP auth.
    }
}
```

Rules:

- The token is never hard-coded into the Rust library.
- The token is never stored in generated Swift bindings.
- Rust validates the token but does not persist it by default.
- Rotating the token requires a server restart with a new `ServerConfig`.
- ABridge keeps each mail account's password and cache key in the Keychain the same way and passes them in `ServerConfig.mail_accounts`. Rust holds them in zeroizing types and never persists them.

### Step 10 — Provider bridge implementation in Swift

Swift implements a single bridge and dispatches to provider modules by name.

`ABridge/Providers/AppleProviderBridge.swift`:

```swift
import Foundation

final class AppleProviderBridge: ProviderBridge {
    func callProvider(request: ProviderRequest) -> ProviderResponse {
        switch request.provider {
        case "eventkit":
            return EventKitProvider.shared.handle(request)
        case "mapkit":
            return MapKitProvider.shared.handle(request)
        default:
            return ProviderResponse(
                ok: false,
                payloadJson: "{}",
                errorJson: #"{"code":"unknown_provider"}"#
            )
        }
    }
}
```

Rules:

- Provider dispatch lives in one bridge type.
- Providers should be thin wrappers over Apple frameworks.
- Providers may deserialize `payload_json` into Apple-specific request types, call the framework, then serialize the response.
- Providers should not own routing, auth, or config validation.
- Unknown providers should return structured errors, not crash.

#### Rust-native providers

The Swift-provider flow and framework-only boundaries in this guide apply to framework-backed providers. Three providers bypass `ProviderBridge` for their own data: Notes and Messages, because the apps have no public framework, and Mail, because it speaks IMAP and SMTP to a remote server.

Notes routes directly from the Rust server to `rust/abridge_core/src/notes/`. Rust reads the app-owned SQLite store read-only, decodes note bodies and tables, and runs fixed JXA through `/usr/bin/osascript` for writes, with user input only as JSON on the script's stdin. Notes owns all mutations and iCloud sync. Rust may also run `/usr/bin/sips` for attachment image renditions; both tools have timeouts.

Messages routes directly from the Rust server to `rust/abridge_core/src/messages/`. Rust reads `~/Library/Messages/chat.db` read-only, one read transaction per snapshot. It decodes the text Messages archives in `attributedBody` (`typedstream.rs`), folds tapbacks into the message they target (`rows.rs`), and ranks message text from an in-memory index (`search.rs`). `messages_send_message` runs one fixed JXA script (`script.rs`) with the request as JSON on stdin, then confirms the send by polling `chat.db` for the new outgoing rows (`send.rs`). Messages performs every send, and Rust never writes to its store. Contact names and Vision text come from the Swift providers through `ProviderBridge`, when those are enabled.

Notes and Messages share one runner, `rust/abridge_core/src/osascript.rs`. `run_jxa` starts `/usr/bin/osascript -l JavaScript -e <fixed script>`, writes the input to stdin, and kills the child at its timeout. Each provider maps the runner's outcome to its own error codes.

Swift only registers Notes and Messages, checks the Notes and Messages folders independently, and presents each in macOS Access. The Messages attachments folder is optional for text. One `AutomationService` per app (`AutomationTarget.notes`, `AutomationTarget.messages`) reads and requests Automation consent. `ScriptedAppCapabilityGate` decides which capability IDs reach the server: none without access to that app’s folder, and no write capability without that app’s Automation grant. `messages.send` is opt-in (`CapabilityCatalog.optInCapabilityIDs`), so turning the Messages card on enables Read and Search only. Both providers use temporary fixture stores/files instead of the bridge test seam, and Messages a fake script runner for sends. Root `AGENTS.md` and `docs/conventions.md` define their write-safety guards, permissions, agent-facing shapes, and attachment limits. Framework-backed providers keep their thin Swift adapters and Rust response shaping.

Mail routes directly from the Rust server to `rust/abridge_core/src/mail/`, which links three crates with one job each:

| Crate | Responsibility | Does not do |
|-------|----------------|-------------|
| `abridge_mail_net` | Async IMAP session and SMTP submission over `tokio` and `rustls`; account verification | Storage, MIME parsing |
| `abridge_mail_store` | One SQLCipher database per account: cache, FTS5 index, threading, identifiers | Network, async |
| `abridge_mail_content` | MIME parsing, HTML to Markdown, quote and signature split, compose, HTML export | I/O, async |

```
Swift: Mail tab → MailAccountsStore → Keychain (password, cache key) + AppSettings (account settings)
          │  ServerConfig.mail_accounts / mail_data_dir
          │  verify_mail_account(), ServerHandle.mail_account_statuses(), delete_mail_account_data()
          ▼
abridge_core/src/mail   config, runtime, sync, ops, tools
          ├── abridge_mail_store     encrypted cache + search index
          ├── abridge_mail_net       ── TLS ──► IMAP / SMTP server
          └── abridge_mail_content   email to Markdown, Markdown to email
```

`MailRuntime` starts with the server when `mail_accounts` is not empty and runs one supervised sync task per account on the server's Tokio runtime. A task opens the cache, logs in, and runs a full pass: list the mailboxes, sync each one (the inbox first, then Gmail's All Mail, then the rest; with QRESYNC when the server enabled it and the cache holds a complete earlier pass, else by UID and flag reconciliation), fetch bodies newest first, and purge messages that have been in no mailbox for a day. Bodies are fetched in batches of at most 50 messages and 4 MiB per command, over up to 3 connections during a backlog, the sync session included; the extra connections start on bodies as soon as the inbox is listed. When the server limits the account (`throttled`), the batch goes back to the queue and the extra connections are dropped for the rest of the pass. A message of up to 2 MiB is fetched whole with its attachments. A larger one gets its text parts only, and its attachments are fetched when a tool asks. Between passes the task holds `IDLE` on the inbox, the only live mailbox. Every 2 minutes it probes the counters of every mailbox with one `LIST-STATUS` command (one `STATUS` per mailbox when the server lacks it) and syncs only the mailboxes that changed, and every 15 minutes it runs a full pass. Without `CONDSTORE`, a flag change that alters no counts shows only after the full pass. A failure reconnects with a backoff from 2 seconds to 5 minutes. A rejected password stops the task until the configuration changes.

A server that advertises `X-GM-EXT-1` is treated as Gmail: messages are identified by `X-GM-MSGID` and threaded by `X-GM-THRID`, labels are mailboxes over one All Mail, and archiving removes the inbox label. `docs/conventions.md` § Summary and detail lists what that changes for agents.

Tool calls read the cache first. For what the cache lacks, and for every write, they use a second IMAP session per account, so they never wait behind `IDLE`; with the body connections, an account uses at most 4. A read of one mailbox (a thread list or search that names it, or opening a thread or message) refreshes that mailbox first when its last check is older than 60 seconds, waiting up to about 2 seconds. A read over `all` or `everywhere` and the mailbox and account lists answer from the cache and ask the sync task for a probe. A write goes to the server first, and the cache then takes the server's answer.

The FFI surface is small: `MailAccountConfig` records in `ServerConfig`, `verify_mail_account(account)` (blocking; it returns `MailAccountVerification { ok, code, message }`), `ServerHandle.mail_account_statuses()` (one `MailAccountStatus { identifier, state, message_count, indexed_count, last_sync_utc, last_error }` per account, with state `Connecting`, `Syncing`, `Idle`, `Offline`, `AuthFailed`, or `Error`, and `Offline` for every account while the server is stopped), and `delete_mail_account_data(mail_data_dir, identifier)`.

Swift keeps the account list and two Keychain items per account, restarts the server on any account change, and implements the bridge provider `webkit`: `render_pdf` prints a mail export to PDF, and `merge_pdfs` joins the parts of a combined export. Mail uses an in-process IMAP/SMTP fake instead of the bridge test seam. `docs/conventions.md` § Mail security and § JSON and payloads define its storage, transport, content rules, agent-facing shapes, and limits.

### Step 11 — Provider module pattern for Apple APIs

Each Apple framework gets its own small module with one clear purpose.

Example layout:

```text
ABridge/Providers/
  EventKit/
    EventKitProvider.swift
    EventKitModels.swift
  Contacts/
    ContactsProvider.swift
  MapKit/
    MapKitProvider.swift
```

Example provider:

```swift
import Foundation
import EventKit

final class EventKitProvider {
    static let shared = EventKitProvider()

    private let store = EKEventStore()

    func handle(_ request: ProviderRequest) -> ProviderResponse {
        switch request.operation {
        case "list_calendars":
            return listCalendars()
        default:
            return ProviderResponse(
                ok: false,
                payloadJson: "{}",
                errorJson: #"{"code":"unknown_operation"}"#
            )
        }
    }

    private func listCalendars() -> ProviderResponse {
        let calendars = store.calendars(for: .event).map { ["title": $0.title] }
        let data = try? JSONSerialization.data(withJSONObject: calendars)
        let json = data.flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
        return ProviderResponse(ok: true, payloadJson: json, errorJson: nil)
    }
}
```

Provider rules:

- Keep modules small and framework-specific.
- Centralize permission prompts in Swift-owned app services, not buried in provider logic when possible.
- Treat Apple frameworks as the system of record.
- Do not copy domain logic from Rust into providers.

---

## 4. Embedded server architecture

### Startup sequence

```
App launch
  → Swift loads settings
  → Swift loads or creates bearer token in Keychain
  → Swift reads each mail account's password and cache key from Keychain
  → Swift constructs ServerConfig
  → Swift creates AppleProviderBridge
  → Swift calls create_server(...)
  → Swift calls start_server(...)
  → Rust starts one sync task per mail account
  → Rust binds 127.0.0.1:<port> and starts HTTP server
```

### Shutdown sequence

```
App termination or server disable
  → Swift calls stop_server(...)
  → Rust begins graceful shutdown
  → Listener closes
  → In-flight requests drain or time out
  → Port is released
  → Mail sync tasks stop and the mail caches close
```

### Restart behavior

Recreate the server handle when any of these change:

- Host
- Port
- Bearer token
- Enabled providers
- Mail accounts, their switches, or their passwords

Do not attempt to hot-edit a live server object in place unless you have a concrete need and tests for reconfiguration semantics. For a bootstrap template, stop and recreate is simpler and more predictable.

### Server lifecycle ownership

- Swift decides when the server should exist.
- Rust decides how the server runs internally once started.
- Swift may poll `server_status()` for settings/status UI.
- Rust should expose enough diagnostics for UI and logs, but not UI-specific presentation logic.

---

## 5. Config model

Use one explicit runtime config record passed from Swift to Rust.

### Required fields

| Field | Type | Owner | Notes |
|-------|------|-------|-------|
| `host` | `String` | Swift settings UI | Default `127.0.0.1` |
| `port` | `u16` | Swift settings UI | Default example `3020` |
| `bearer_token` | `String` | Swift Keychain | Non-empty, runtime only |
| `enabled_providers` | `[ProviderConfig]` | Swift settings UI | Drives provider availability |
| `mail_accounts` | `[MailAccountConfig]` | Swift settings UI and Keychain | Empty means no mail runtime and no mail tools; password and cache key are runtime only |
| `mail_data_dir` | `String` | Swift | Absolute directory that holds one encrypted cache per mail account |

### Validation matrix

Canonical contract for `validate_config()` in `rust/abridge_core/src/config.rs`. PR specs implement rows by PR column; naming philosophy for provider IDs lives in `docs/conventions.md` § Providers and operations.

| Field | Rule | Error message | PR |
|-------|------|---------------|-----|
| `host` | Non-blank after trim | `host must not be blank` | 2a |
| `host` | Loopback allowlist: `127.0.0.1`, `localhost`, `::1` | `host must be loopback` | 2a |
| `port` | `> 0` | `port must not be 0` | 2a |
| `enabled_providers[].name` | Non-blank after trim | `provider name must not be blank` | 2a |
| `enabled_providers[].name` | Lowercase, no whitespace | `invalid provider name: {name}` | 2a |
| `enabled_providers[].name` | Unique after trim | `duplicate provider name: {name}` | 2a |
| `bearer_token` | Non-empty | `bearer token must not be empty` | 2d |
| `enabled_providers` | At least one enabled (if app requires) | TBD | later |
| `mail_data_dir` | Absolute path, when any mail account is configured | `mail data directory must be an absolute path` | mail |
| `mail_accounts[].identifier` | 8 characters of `a-z` and `0-9` | `mail account identifier must be 8 characters of a-z and 0-9` | mail |
| `mail_accounts[].identifier` | Unique | `duplicate mail account identifier: {identifier}` | mail |
| `mail_accounts[].address` | One `@`, a dotted domain, no whitespace, at most 254 characters | `mail account {identifier}: address is not a valid email address` | mail |
| `mail_accounts[].address` | Unique, case-insensitive | `duplicate mail account address: {address}` | mail |
| `mail_accounts[].imap_host`, `.smtp_host` | Non-empty, no whitespace | `mail account {identifier}: IMAP host must not be blank` (or `SMTP`) | mail |
| `mail_accounts[].imap_port`, `.smtp_port` | `> 0` | `mail account {identifier}: ports must not be 0` | mail |
| `mail_accounts[].username` | Non-blank after trim | `mail account {identifier}: username must not be blank` | mail |
| `mail_accounts[].password` | Non-empty | `mail account {identifier}: password must not be empty` | mail |
| `mail_accounts[].database_key` | 64 hexadecimal characters | `mail account {identifier}: database key must be 64 hexadecimal characters` | mail |

Notes:

- Validation runs at `create_server()`, not lazily on first request.
- `ProviderRequest.provider` / `.operation` shape checks are request-time (PR 2b+ routing), not config-time.

### Recommended defaults

```text
host = "127.0.0.1"
port = 3020
enabled_providers = app-defined
```

Store user preferences on the Swift side. Treat Rust as the validation and execution engine, not the source of persisted UI settings.

---

## 6. Auth model

### Transport default

Use HTTP on localhost as the primary MCP transport:

```text
http://127.0.0.1:<port>/mcp
```

### Bearer token handling

- Swift stores the token in Keychain.
- Swift injects the token into `ServerConfig` at startup.
- Rust enforces bearer token auth on authenticated endpoints.
- Requests without the token should fail with an auth error. The token arrives as `Authorization: Bearer <token>`, or as the last path segment of `POST /mcp/<token>` for clients whose setup command cannot send a header.

### Auth responsibilities

| Concern | Owner |
|---------|-------|
| Secure token storage | Swift |
| Mail password and cache key storage | Swift |
| Header and path token parsing | Rust |
| Token comparison | Rust |
| Unauthorized response shape | Rust |
| Token rotation UI | Swift |

### Security defaults

- Bind to `127.0.0.1` by default
- No remote access by default
- Do not silently fall back to unauthenticated MCP
- Do not log bearer tokens, mail passwords, or mail cache keys
- Reach mail servers over TLS only, with certificate validation
- Treat all client input as untrusted

---

## 7. MCP HTTP endpoints

The embedded Rust server should expose a small set of operational endpoints.

### Required endpoints

| Path | Purpose |
|------|---------|
| `/mcp` | MCP HTTP endpoint |
| `/mcp/<token>` | The same endpoint with the bearer token in the path, for clients that cannot send a header |
| `/health` | Lightweight health check |
| `/status` | Optional structured status payload for diagnostics |

### Health endpoint behavior

`/health` should be cheap and safe to call repeatedly. It should answer whether the server is alive and listening. It does not need to expose auth-sensitive details.

Minimal example response:

```json
{
  "ok": true
}
```

### Status endpoint behavior

`/status` can expose:

- bound host and port
- running/stopped state
- provider enabled/healthy state
- last startup or runtime error

Keep the response operational, not product-specific.

---

## 8. Integration patterns reference

### Swift starts Rust

```text
App lifecycle → ServerService → generated UniFFI API → Rust ServerHandle
```

- Initialize logging once at startup.
- Load token from Keychain before creating the server.
- Recreate the server on config changes that affect transport or auth.

### Rust calls Swift

```text
HTTP request → Rust route → provider registry → ProviderBridge callback
  → Swift provider adapter → Apple framework
```

- Rust chooses which provider to invoke.
- Swift performs only framework-specific work.
- Swift returns structured JSON payloads or errors.

### Error propagation

```text
Rust CoreError (thiserror + uniffi::Error)
  → generated Swift CoreError
    → hand-written AppError
      → SwiftUI Text with .textSelection(.enabled)
```

Never discard the Rust error class at the Swift boundary. Translate it once, centrally.

### Changing the FFI API

1. Edit Rust types/functions in `abridge_core`
2. `just lint-rust && TZ=UTC just test-rust`
3. `just build-rust`
4. Fix Swift call sites in hand-written services
5. Never patch `abridge_core.swift` manually

---

## 9. Rust best practices

> **Canonical reference:** `docs/conventions.md` — naming, libraries, formatting, errors, concurrency, and testing. This section summarizes patterns used in the bootstrap template.

### Toolchain and style

| Rule | Value |
|------|-------|
| Edition | 2024 |
| MSRV | 1.100.1 |
| UniFFI | 0.31 |
| Formatting | `rustfmt.toml`: 120 cols, 2-space indent |
| Lint | `cargo clippy -- -D warnings` |
| File size | ~150 lines per module; split by responsibility |

### Errors

- Use `thiserror` for error enums.
- Add `#[derive(uniffi::Error)]` for FFI-exposed errors.
- Return `Result<T, CoreError>` on all user-input paths.
- Classify errors precisely before generic fallback buckets.
- Never `unwrap()` / `expect()` on user input or external data paths.

### Logging

- Use `tracing` in Rust.
- Export `init_logging()` and call it from Swift startup.
- Disable ANSI in FFI contexts.
- Include server lifecycle and auth failure events in logs.

### Config and input validation

- Validate all config before server start.
- Validate request payload sizes before parsing.
- Validate provider names and operations before callback dispatch.
- Keep auth and config validation in Rust, not in Swift providers.

### Async and runtimes

- A long-running server should own its Tokio runtime or runtime handle explicitly.
- `start()` should fail cleanly if the port cannot be bound.
- `stop()` should support graceful shutdown.
- Prefer explicit shutdown signaling over dropping tasks and hoping the runtime unwinds cleanly.

### Testing

- Unit tests: `#[cfg(test)]` in-module
- Integration tests: `tests/` directory
- Use mock provider bridges for server tests
- Use the in-process IMAP/SMTP fake for mail tests
- Use SQLite fixture stores for Notes and Messages tests, and a fake script runner for Messages sends
- Run tests with `TZ=UTC`

---

## 10. Swift best practices

### Concurrency

- Use Swift 6 strict concurrency rules.
- Use `@Observable` for UI stores.
- Mark UI-driving stores `@MainActor`.
- Use `@concurrent` when wrapping blocking FFI calls that should not run on the main actor.
- Avoid `Task.detached` unless you have a concrete isolation reason.

### Generated bindings

- Treat generated `abridge_core.swift` as read-only.
- Add hand-written wrappers in `Services/`.
- Do not mix generated and hand-written code in one file.

### Error presentation

- Convert generated Rust errors into app-level Swift errors in one place.
- Surface operational errors in SwiftUI with text selection enabled.
- Keep user-visible server errors copyable for debugging.

Example:

```swift
Text(error.message)
    .foregroundStyle(.red)
    .textSelection(.enabled)
```

### Provider adapters

- Keep providers thin.
- Prefer one provider module per Apple framework.
- Put permissions, settings, and lifecycle orchestration in Swift app services rather than scattering them across providers.

---

## 11. Testing strategy

### Rust unit tests

Test validation, auth, routing, and provider dispatch in Rust.

Example:

```rust
#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rejects_empty_token() {
    let config = ServerConfig {
      host: "127.0.0.1".into(),
      port: 3020,
      bearer_token: "".into(),
      enabled_providers: vec![],
    };

    assert!(create_server(config, Box::new(MockProviderBridge)).is_err());
  }
}
```

### Mock provider bridge

The main embedded-server test seam is a fake `ProviderBridge`.

Example:

```rust
struct MockProviderBridge;

impl ProviderBridge for MockProviderBridge {
  fn call_provider(&self, request: ProviderRequest) -> ProviderResponse {
    ProviderResponse {
      ok: true,
      payload_json: format!(r#"{{"provider":"{}","operation":"{}"}}"#, request.provider, request.operation),
      error_json: None,
    }
  }
}
```

Use it to test:

- provider dispatch
- auth enforcement
- unknown provider handling
- server lifecycle behavior

### Swift tests

Create a `ABridgeTests` target and test the hand-written Swift services.

Example:

```swift
import Testing
@testable import ABridge

@Suite("ServerService")
struct ServerServiceTests {
    @Test("status is nil before start")
    @MainActor
    func statusBeforeStart() {
        let service = ServerService()
        #expect(service.status() == nil)
    }
}
```

### UTC guidance

Set `TZ=UTC` for deterministic timestamp assertions in Rust and Swift test commands.

---

## 12. Smoke testing the embedded server

### Health check

Once the app has started the server on port `3020`, verify the listener:

```sh
curl http://127.0.0.1:3020/health
```

Expected result: a successful health response such as `{"ok":true}`.

### Authenticated MCP request expectations

MCP requests require the bearer token, in the `Authorization` header or as the last path segment (`/mcp/<token>`).

Example:

```sh
curl http://127.0.0.1:3020/mcp \
  -H "Authorization: Bearer <token>" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}'
```

Expected behavior:

- Valid token: request reaches the MCP handler
- Missing or invalid token: auth error response
- Disabled or unknown provider: structured provider error, not a crash

### Local HTTP MCP configuration notes

Development clients should be configured against a local HTTP URL, not a spawned binary. The exact MCP client config format varies, but the stable facts are:

- endpoint points at `http://127.0.0.1:<port>/mcp`
- auth uses a bearer token, in the `Authorization` header or, for a client that cannot send one, at the end of the address (`/mcp/<token>`)
- the macOS app must be running before the client connects

This template intentionally does not make Cursor, Claude Desktop, or other client-specific config snippets the primary usage model, because the architecture is app-hosted rather than tool-spawned.

---

## 13. justfile

`justfile`:

```just
# Build Rust core + XCFramework + Swift bindings (macOS)
build-rust:
    cd rust && ./build-macos.sh

test-rust:
    cd rust && TZ=UTC cargo test

lint-rust:
    cd rust && cargo clippy -- -D warnings

test-swift:
    TZ=UTC xcodebuild test -project ABridge.xcodeproj -scheme ABridge \
        -only-testing:ABridgeTests -destination 'platform=macOS' -quiet

test-all: test-rust test-swift

clean-rust:
    cd rust && cargo clean
    rm -rf ABridgeCore

rebuild: clean-rust build-rust
```

---

## 14. New app checklist

Copy this when spinning up a project from the template:

- [ ] Create Xcode macOS SwiftUI app target
- [ ] Create Rust workspace with one `abridge_core` crate
- [ ] Add `error.rs`, `config.rs`, `auth.rs`, `server.rs`, `providers.rs`, `diagnostics.rs`, `logging.rs`
- [ ] Export the Rust server lifecycle through UniFFI
- [ ] Add `build-macos.sh` and `justfile`
- [ ] Run `just build-rust`; link XCFramework in Xcode
- [ ] Copy generated `abridge_core.swift` into `ABridge/Services/`
- [ ] Add `ServerService.swift` and `KeychainService.swift`
- [ ] Add `AppleProviderBridge.swift`
- [ ] Add at least one provider module under `Providers/`
- [ ] Add status UI for server and providers
- [ ] Verify `curl http://127.0.0.1:3020/health`
- [ ] Verify authenticated MCP initialization over HTTP
- [ ] Add Rust tests with a mock provider bridge
- [ ] Add Swift tests for hand-written services

---

## 15. What to add per app

This template deliberately stops early. Each new app adds its own:

| Concern | Where it usually lives |
|---------|------------------------|
| Settings persistence | Swift settings models + storage service |
| Apple framework permissions | Swift services and providers |
| Domain-specific request/response schemas | Rust `mcp.rs` and `providers.rs` |
| Business logic | Rust `abridge_core/src/` |
| Provider-specific Apple integration | `ABridge/Providers/` |
| Status and diagnostics UI | SwiftUI views + `server_status()` polling |

Keep the shell thin. Put server logic in Rust. Add Swift only where the platform requires it.
