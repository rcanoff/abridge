# Security Policy

## Report a security issue

Report security issues privately through [GitHub's security advisory form](https://github.com/rcanoff/abridge/security/advisories/new). Do not report security vulnerabilities on the public issue tracker.

## Vulnerability coordination

Confirmed vulnerabilities are coordinated through the [GitHub Security Advisory](https://docs.github.com/en/code-security/security-advisories) opened for the issue. Affected parties include the reporter, users of ABridge, and downstream maintainers where relevant.

## Security advisories

Security fixes are disclosed through [GitHub release notes](https://github.com/rcanoff/abridge/releases).

## What ABridge protects

ABridge serves MCP on `127.0.0.1` behind a bearer token. For each mail account it keeps a password and a cache key in the Keychain and an encrypted cache of the account's mail on disk. [docs/conventions.md](docs/conventions.md#auth-conventions) specifies the endpoint's authentication, and [docs/conventions.md](docs/conventions.md#mail-security) specifies how mail is stored, sent, and bounded.

Report any way to reach the MCP endpoint without the token, to read mail or a credential outside those rules, to make ABridge fetch remote content named by a message other than the `https` images a caller asked for with `remote_images`, or to make an export write outside the folder it was given.
