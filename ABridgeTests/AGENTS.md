# AGENTS.md — ABridgeTests

Scoped rules for the test target. Root `AGENTS.md` still applies.

## Required skills

All test work in this directory requires **swift-testing-pro** before writing or reviewing code.

For tests covering SwiftUI stores or views, also load **swiftui-pro**.

## Mail

Mail tests use `MockMailCredentialStore` and `MockMailCoreService`; they never touch the real Keychain or a mail server. `WebKitProvider` tests inject a `WebKitPDFRendering` double. Fixture people are made up (`Jordan Park`, `jpark@example.com`).