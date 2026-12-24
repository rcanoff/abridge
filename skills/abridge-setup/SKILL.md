---
name: abridge-setup
description: Use when a user wants to connect Grok Bot to Apple apps through ABridge on a Mac, install or restore abridge-connect, or resolve pairing, verification or Command MCP errors.
---

# ABridge setup

Connect the **Bot’s Linux computer** to the user’s running ABridge Mac app. This is a Command MCP connector, not a localhost URL, shell alias or public HTTPS service.

## Before installing

**Every Bot on this Grok account can use the selected ABridge agent’s current and future permissions.** They share a computer and its credentials. If the user needs isolation between these Bots, stop. Explain this and get consent unless the user already acknowledged it in the setup request. Do not ask them to reconfirm steps they already authorized. A different Grok account has a different computer and needs its own ABridge agent and pairing.

On the Mac (Apple silicon, macOS 26+, ABridge 0.19.0 or later), have the user turn on **macOS Access → Experimental features**. In **MCP Server**, turn on **Enable server**, resume if paused, and enable **Allow remote access**. Keep the Mac awake.

## Choose setup, upgrade or recovery

Look at the existing ABridge Command connector in Grok before choosing. Its argument after `stdio` is the profile in use, such as `grok` or `grok-2`. With no argument after `stdio`, the profile is `default`. Do not assume `grok`. Check only whether `~/.abridge-connect/<profile>.key` exists, with `test -e`.

If there is no ABridge connector, list only the filenames in `~/.abridge-connect/`, if that folder exists. Each `<profile>.key` is a saved profile. A filename does not show which Mac or agent it belongs to, or whether it still works. Never open, read, print, copy, replace or delete a key file.

Then have the user open **Agents → [Agent] → Connections** on the Mac for the agent this computer uses. A saved pairing shows the device name, agent and 16-character fingerprint, with **Pause** or **Resume** and **Revoke…**. It does not show **Pair Device…** or the Grok setup buttons. That is expected, not an error.

| What you find | Do this |
| --- | --- |
| Connector and its profile exist, and the user confirms the row is this computer, on the intended Mac and agent, with the intended permissions | **Upgrade.** Install, skip pairing and keep the profile. |
| Connector exists, but its profile is missing, or the user confirms its device was revoked or is no longer listed | **Recovery.** Install, then pair with an unused profile name. |
| No ABridge connector and no `.key` files | **Setup.** Install, then pair as `grok`. |
| No ABridge connector, but one or more `.key` files | Show the user the profile names and ask which one, if any, this computer used with the intended agent. Reuse it only if they confirm that profile and its current row on the Mac: install, skip pairing and register that profile. If they confirm that none has a current pairing, use **Recovery**. If they are unsure, stop. |
| Several ABridge connectors, a different agent or an uncertain identity | **Stop** and ask the user. Do not register, test or pair anything yet. |

To pair, the user needs a dedicated, minimally privileged agent with no remote connection. For a new one, choose **Custom** as the client. Its **Connections** tab must show **Listening for paired devices** under **Tailcat (Grok Bot or another computer)**. Stop if the server is unavailable or **Pair Device…** is disabled.

Each agent has one remote connection, even while paused. If the chosen agent’s connection belongs to another computer or account, have the user choose **Add Agent** or **Duplicate Agent…**. Duplicating copies permissions, not connections. Never have them revoke another computer just to finish setup. If a missing profile’s old device is still listed, ask the user to confirm its name and fingerprint and choose **Revoke…** before pairing that agent again.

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

## Pair (setup or recovery only)

Skip this section for a confirmed existing pairing.

1. Choose the profile name: `grok` for **Setup**, or an unused name such as `grok-2` for **Recovery**. Check that its `.key` file does not exist, with `test -e`. If it does, choose another name. Use the chosen name for `<profile>` below.
2. Ask for `ABRIDGE_INVITATION` using Grok Bot’s **masked secure secret card**, not a chat message or a login form. Tell the user: confirm this is the intended Grok account, open the secure form, choose **Pair Device…** in the intended agent’s **Connections** tab on the Mac, check the agent name, name the device, then paste **Copy Invitation** only in the masked field. This one-use invitation expires within five minutes; Grok’s vault can retain the expired value. Never ask for a Mac bearer token or a permanent key. Never reuse an earlier card value.
3. After submission, run the verified absolute executable with `pair --from-env <profile>`. Grok injects the variable. Never expand, inspect, echo or pass its value in a command, argument, file, URL, log or connector configuration. Keep the process running and read its stderr as it arrives. If secure injection is unavailable, offer a private terminal takeover with `pair <profile>` instead. Never accept a secret in ordinary chat.
4. Show the **16-character fingerprint** from that running command immediately. The user must compare all characters with the Mac and approve there. Reject any mismatch. Wait for `Paired with ABridge.` and a successful exit before registration. Do not require another confirmation message if the command has already succeeded.

## Register and check

Add **ABridge** through Grok Bot’s custom connector action. If a connector already exists, check its settings with the user rather than overwriting it. If manual setup is needed: **Connect apps → Add a custom connector → Command**. Use the actual absolute path printed above, without a shell or environment variables. Example for a home folder of `/home/bot`:

| Field | Value |
| --- | --- |
| Command | `/home/bot/.local/share/abridge-connect/v0.15.1/abridge-connect` |
| Argument 1 | `stdio` |
| Argument 2 | `grok`, or the profile name you confirmed or paired |

**Upgrade:** change only the Command to the newly verified path and restart the connector. Keep every argument and the existing profile. Do not pair again or start a second connector.

**Recovery:** after pairing succeeds, show the user the change, then update the existing connector’s Command and profile argument. Add a connector only if there is none. Leave the old `.key` files in place.

If using manual setup, choose **Add plugin**. In the next message call only `abridge_get_skill_guide` with `{}` through this connector. Report whether it responded, not private records. Do not claim success on registration alone.

## Common mistakes

- **Mismatched fingerprint:** reject and stop. Do not retry. Investigate before another attempt.
- **Expired invitation:** have the user start a new pairing and issue a fresh invitation.
- **Profile in use:** close the other connector using this profile. Do not overwrite or duplicate the key.
- **Permissions changed:** the connector reconnects and requests a fresh tool list. If the list is stale, refresh the connector’s tools or restart it. Do not pair again.
- **No Pair Device… button:** the agent already has a remote connection, or remote access or the server is off. Read the **Connections** tab before changing anything. Do not revoke a working pairing to get the button back.
- **Disconnected:** check the Mac is awake, then have the user read this computer’s row in the agent’s **Connections** tab. **Listening for this device** means the Mac is ready, not that this computer is connected. **Paused. This device can’t connect.** means the user must choose **Resume**; ask first. If remote access is off, ask before having them turn it on. Check the command path and arguments. After an extended outage, restart the connector. Do not replay an interrupted write or send.
- **Device missing after a Mac upgrade:** ABridge keeps one remote connection per agent. Have the user choose an agent with no remote connection, then follow **Recovery**.
- **Remove or change Macs:** choose **Revoke…** on this computer’s row in the agent’s **Connections** tab on the original Mac first. Removing the plugin does not revoke a device key.
