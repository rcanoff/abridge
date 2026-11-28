# AGENTS.md — ABridge (Swift target)

Scoped rules for the macOS app target. Root `AGENTS.md` still applies.

## Providers (`Providers/`)

- Swift providers stay thin: call Apple frameworks and serialize their objects for the Rust boundary.
- Rust `agent_shape` owns the agent-facing summary/detail shapes, omission, search ranking, and binary content separation.
- Follow root `AGENTS.md` § Agent-shaped responses and `docs/conventions.md` § JSON and payloads.
- `WebKit/` is the one bridge provider that serves Rust instead of an MCP tool: `webkit` `render_pdf` prints the sanitized page of a mail export to PDF, and `merge_pdfs` joins the parts of a combined export. Keep JavaScript off, the data store non-persistent, and every load except `about:` and `data:` blocked. With `allow_remote_images`, the only addition is `https` image loads, with cookies blocked and non-TLS authentication challenges cancelled; never add an App Transport Security exception. Write `output_path` files exclusively (mode 0600), never over an existing file.

## Mail (`Models/Mail*`, `Services/Mail*`, `Views/Settings/Mail/`)

- Mail is Rust-native. Swift owns the Mail settings tab, the account list, and the Keychain; it never speaks IMAP or SMTP and never reads message content.
- Passwords and database keys live only in the Keychain (`MailCredentialStoring`). `MailAccount` in `AppSettings` holds the non-secret settings. Read secrets only to build `MailAccountConfig`, and drop them once `createServer` or `verifyMailAccount` has them.
- Verify before saving: `MailAccountsStore` saves an account or a new password only after `verifyMailAccount` succeeds. A new account starts with `allowWrite` and `allowSend` off.
- Rust takes its whole configuration at `createServer`, so every account change (add, remove, a switch, a password) goes through `SettingsStore.applyMailAccountsChange()`, which rebuilds a running server.
- Remove in order: restart the server without the account, then delete its Keychain items, then call `deleteMailAccountData`.
- Security model: `docs/conventions.md` § Mail security.

## Required skills

Read **swiftui-pro** before writing or reviewing SwiftUI in this directory.

- **Views, stores, app structure** → swiftui-pro
- **Concurrency changes** → when **swift-concurrency-pro** is installed, read it too
- Follow `docs/conventions.md` for naming, errors, and formatting