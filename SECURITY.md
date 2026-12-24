# Security Policy

## Report a security issue

Report security issues privately through [GitHub's security advisory form](https://github.com/rcanoff/abridge/security/advisories/new). Do not report security vulnerabilities on the public issue tracker.

## Vulnerability coordination

Confirmed vulnerabilities are coordinated through the [GitHub Security Advisory](https://docs.github.com/en/code-security/security-advisories) opened for the issue. Affected parties include the reporter, users of ABridge, and downstream maintainers where relevant.

## Security advisories

Security fixes are disclosed through [GitHub release notes](https://github.com/rcanoff/abridge/releases).

## What ABridge protects

ABridge serves MCP on `127.0.0.1` behind a bearer token, sent in the `Authorization` header or, for a client that cannot send one, as the last path segment of `/mcp/<token>`. For each mail account it keeps a password and a cache key in the Keychain and an encrypted cache of the account's mail on disk. It reads the Messages database read-only, keeps no copy of it, and sends only through the Messages app, once you turn sending on. A file sent through Messages is copied to `~/Library/Messages/Attachments/abridge/`, and the copy stays there. [docs/conventions.md](docs/conventions.md#auth-conventions) specifies the endpoint's authentication, [docs/conventions.md](docs/conventions.md#mail-security) specifies how mail is stored, sent, and bounded, and [docs/conventions.md](docs/conventions.md#messages-security) specifies how Messages is read and sent.

Remote Access is off by default. When enabled, a separate encrypted listener accepts MCP requests only from paired device keys and applies the current permissions of the selected agent. Use the private prompt or a trusted secret manager for the short-lived invitation. Grok’s masked secret card stores the invitation in its vault and supplies it to the Bot computer as an environment variable. It stays out of ordinary chat but can be available to other processes there; the invitation expires within five minutes and pairing requires separate Mac approval. The permanent profile is a credential: anyone able to read it, including another Bot sharing a Grok computer, can exercise the same grant. Revoke the device on the server Mac if that computer is no longer trusted. Report any way to bypass approval, retain access after revocation, expose a pairing secret, or install an unverified connector.

Report any way to reach the MCP endpoint without the token, to make ABridge log or disclose the token (on `/mcp/<token>` the request path carries it), to read mail, messages, or a credential outside those rules, to write to the Messages database, to send a message while sending is off, to make ABridge fetch remote content named by a message other than the `https` images a caller asked for with `remote_images`, or to make an export or a staged copy write outside the folder it was given.
