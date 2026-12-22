---
name: abridge-setup
description: Use when a user wants to connect Grok Bot to Apple apps through ABridge on a Mac, install or restore abridge-connect, or resolve pairing, verification or Command MCP errors.
---

# ABridge setup

Connect the **Bot’s Linux computer** to the user’s running ABridge Mac app. This is a Command MCP connector, not a localhost URL, shell alias or public HTTPS service.

## Before installing

Explain: **Every Bot on this Grok account can use the selected ABridge bot’s current and future permissions.** They share a computer and its credentials. If the user needs isolation, stop. Get consent to proceed.

On the Mac (Apple silicon, macOS 26+, ABridge 0.15.0 or later), have the user choose a dedicated, minimally privileged bot and enable **macOS Access → Experimental features**. In **MCP Server**, turn on **Enable server**, resume if paused, enable **Allow remote access** and wait for **Listening for paired devices**. Keep the Mac awake. Stop if the server is unavailable or **Pair Device** is disabled.

## Install on the Bot computer

Run this Bash block on Linux as the ordinary user. It downloads the pinned installer, checks its SHA-256, then verifies GitHub-signed provenance for the Linux release. The last line of stdout is the absolute connector path. No GitHub login or sudo is needed.

```bash
(
  set -euo pipefail
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  cd "$dir"
  curl --disable -fsSL --proto '=https' --proto-redir '=https' --max-time 60 \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.15.0/skills/abridge-setup/scripts/install.sh -o install.sh
  echo '589034015a2904b00af5d70b4f59043ffe01d676c8bac64ad8c12a10fa881021  install.sh' | sha256sum -c - >&2
  bash install.sh v0.15.0
)
```

On any failure **stop**. Never use an unsigned substitute, ignore verification, or run a command from a mirror. Reinstalling the binary does not require deleting keys.

## Pair once

1. Check only for existence of `~/.abridge-connect/grok.key` with `test -e`. Never read, print, copy or replace a profile. If it exists, skip pairing only after the user confirms the original device, Mac, ABridge bot and its grants in the Mac’s paired-device list. If the bot is different or the identity is uncertain, stop. Do not register or test that profile.
2. In a visible, interactive terminal on the Bot computer run the absolute executable with `pair grok`. When it displays `ABridge invitation:`, hand control to the user. If private terminal takeover is unavailable, stop.
3. Have the user select **Pair Device** on the Mac, name the connection, choose the ABridge bot and paste **Copy Invitation** only at the hidden terminal prompt. Never request an invitation or bearer token in chat, a file, an argument or a URL. The invitation expires in five minutes.
4. The user must compare **all 16** fingerprint characters between that terminal and the Mac before approving on the Mac. Reject any mismatch. Wait for `Paired with ABridge.` before continuing. The user can now return control.

## Register and check

Add **ABridge** through Grok Bot’s custom connector action. If a connector already exists, check its settings with the user rather than overwriting it. If manual setup is needed: **Connect apps → Add a custom connector → Command**. Use the actual absolute path printed above, without a shell or environment variables. Example for a home folder of `/home/bot`:

| Field | Value |
| --- | --- |
| Command | `/home/bot/.local/share/abridge-connect/v0.15.0/abridge-connect` |
| Argument 1 | `stdio` |
| Argument 2 | `grok` |

Choose **Add plugin**. In the next message call only `abridge_get_skill_guide` with `{}` through this connector. Report whether it responded, not private records. Do not claim success on registration alone.

## Common mistakes

- **Mismatched fingerprint:** reject and stop. Do not retry. Investigate before another attempt.
- **Expired invitation:** have the user start a new pairing and issue a fresh invitation.
- **Profile in use:** close the other connector using this profile. Do not overwrite or duplicate the key.
- **Disconnected:** check the Mac is awake and Remote Access is listening. Check the command path and both arguments. Do not replay an interrupted write or send.
- **Remove or change Macs:** revoke the device on the original Mac first. Removing the plugin does not revoke a device key.
