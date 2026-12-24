---
name: abridge-setup
description: Use when a user wants to connect Grok Bot to Apple apps through ABridge on a Mac, install or restore abridge-connect, or resolve pairing, verification or Command MCP errors.
---

# ABridge setup

Connect the **Bot’s Linux computer** to the user’s running ABridge Mac app. This is a Command MCP connector, not a localhost URL, shell alias or public HTTPS service.

## Before installing

**Every Bot on this Grok account can use the selected ABridge agent’s current and future permissions.** They share a computer and its credentials. If the user needs isolation, stop. Explain this and get consent unless the user already acknowledged it in the setup request. Do not ask them to reconfirm steps they already authorized.

On the Mac (Apple silicon, macOS 26+, ABridge 0.15.0 or later), have the user choose a dedicated, minimally privileged ABridge agent and enable **macOS Access → Experimental features**. In **MCP Server**, turn on **Enable server**, resume if paused, enable **Allow remote access** and wait for **Listening for paired devices**. Keep the Mac awake. Stop if the server is unavailable or **Pair Device** is disabled.

## Install on the Bot computer

Run this Bash block on Linux as the ordinary user. It downloads the pinned installer, checks its SHA-256, then verifies GitHub-signed provenance for the Linux release. The last line of stdout is the absolute connector path. No GitHub login or sudo is needed.

```bash
(
  set -euo pipefail
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  cd "$dir"
  curl --disable -fsSL --proto '=https' --proto-redir '=https' --max-time 60 \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.15.1/skills/abridge-setup/scripts/install.sh -o install.sh
  echo '589034015a2904b00af5d70b4f59043ffe01d676c8bac64ad8c12a10fa881021  install.sh' | sha256sum -c - >&2
  bash install.sh v0.15.1
)
```

On any failure **stop**. Never use an unsigned substitute, ignore verification, or run a command from a mirror. Reinstalling the binary does not require deleting keys.

## Pair once

1. Check only for existence of `~/.abridge-connect/grok.key` with `test -e`. Never read, print, copy or replace a profile. If it exists, skip pairing only after the user confirms the original device, Mac, ABridge agent and its grants in the Mac’s paired-device list. If the ABridge agent is different or the identity is uncertain, stop. Do not register or test that profile.
2. Ask for `ABRIDGE_INVITATION` using Grok Bot’s **masked secure secret card**, not a chat message or a login form. Tell the user: open the secure form, choose **Pair Device** on the Mac, name the connection, select the ABridge agent, then paste **Copy Invitation** only in the masked field. This one-use invitation expires within five minutes; Grok’s vault can retain the expired value. Never ask for a Mac bearer token or a permanent key. Never reuse an earlier card value.
3. After submission, run the verified absolute executable with `pair --from-env grok`. Grok injects the variable. Never expand, inspect, echo or pass its value in a command, argument, file, URL, log or connector configuration. Keep the process running and read its stderr as it arrives. If secure injection is unavailable, offer a private terminal takeover with `pair grok` instead. Never accept a secret in ordinary chat.
4. Show the **16-character fingerprint** from that running command immediately. The user must compare all characters with the Mac and approve there. Reject any mismatch. Wait for `Paired with ABridge.` and a successful exit before registration. Do not require another confirmation message if the command has already succeeded.

## Register and check

Add **ABridge** through Grok Bot’s custom connector action. If a connector already exists, check its settings with the user rather than overwriting it. If manual setup is needed: **Connect apps → Add a custom connector → Command**. Use the actual absolute path printed above, without a shell or environment variables. Example for a home folder of `/home/bot`:

| Field | Value |
| --- | --- |
| Command | `/home/bot/.local/share/abridge-connect/v0.15.1/abridge-connect` |
| Argument 1 | `stdio` |
| Argument 2 | `grok` |

For an upgrade with a confirmed existing pairing, change only the Command to the newly verified path and restart the connector. Keep both arguments and the existing profile. Do not start a second connector.

If using manual setup, choose **Add plugin**. In the next message call only `abridge_get_skill_guide` with `{}` through this connector. Report whether it responded, not private records. Do not claim success on registration alone.

## Common mistakes

- **Mismatched fingerprint:** reject and stop. Do not retry. Investigate before another attempt.
- **Expired invitation:** have the user start a new pairing and issue a fresh invitation.
- **Profile in use:** close the other connector using this profile. Do not overwrite or duplicate the key.
- **Permissions changed:** the connector reconnects and requests a fresh tool list. If the list is stale, refresh the connector’s tools or restart it. Do not pair again.
- **Disconnected:** check the Mac is awake and Remote Access is listening. Check the command path and both arguments. After an extended outage, restart the connector. Do not replay an interrupted write or send.
- **Remove or change Macs:** revoke the device on the original Mac first. Removing the plugin does not revoke a device key.
