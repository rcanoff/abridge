---
name: abridge-setup
description: Use when a user wants to connect Grok Bot to Apple apps through ABridge on a Mac, install or restore abridge-connect, or resolve pairing, verification or Command MCP errors.
---

# ABridge setup

Connect the **Bot’s Linux computer** to the user’s running ABridge Mac app. This is a Command MCP connector, not a localhost URL, shell alias or public HTTPS service.

## Before installing

**Every Bot on this Grok account can use the selected ABridge agent’s current and future permissions.** They share a computer and its credentials. If the user needs isolation between these Bots, stop. Explain this and get consent unless the user already acknowledged it in the setup request. Do not ask them to reconfirm steps they already authorized. A different Grok account has a different computer and needs its own ABridge agent and pairing.

This setup needs all of the following:

- **Mac:** Apple silicon, macOS 26+ and ABridge 0.22.0 or later. If it is older, have the user update it first.
- **Grok:** a Grok Bot Linux computer, a masked secure secret card that injects a new custom-named field into your command, and permission to add a custom **Command** connector. The user’s plan or team policy can block any of these. Do not promise that a plan includes them or that ABridge is listed in Grok’s marketplace.
- **Bot computer:** Linux on x86_64 or aarch64, glibc 2.38 or later, Bash and curl. This applies to setup, upgrade and recovery. For example, Debian 13 works and Debian 12 does not.
- **Network:** access from the Bot computer to public GitHub downloads.

If something is missing or blocked, **stop** and tell the user what it is. Do not work around a policy, download from elsewhere, move the user to a terminal or ask for a secret in chat. The user never needs a terminal; you run every command on the Bot computer.

On the Mac, have the user turn on **macOS Access → Experimental features**. In **MCP Server**, turn on **Enable server**, resume if paused, and enable **Allow remote access**. These are the user’s choices. Keep the Mac awake.

## Choose setup, upgrade or recovery

Look at the existing ABridge Command connector in Grok before choosing. Inspect only its Command path and arguments. The argument after `stdio` is the profile in use, such as `grok` or `grok-2`. With no argument after `stdio`, the profile is `default`. Do not assume `grok`. Check only whether `~/.abridge-connect/<profile>.key` exists, with `test -e`.

If there is no ABridge connector, list only the filenames in `~/.abridge-connect/`, if that folder exists. Each `<profile>.key` is a saved profile. A filename does not show which Mac or agent it belongs to, or whether it still works. Never open, read, print, copy, replace or delete a key file.

Then have the user open **Agents → [Agent] → Connections** on the Mac for the agent this computer uses. A saved pairing shows the device name, agent and 16-character fingerprint, with **Pause** or **Resume** and **Revoke…**. It does not show **Pair Device…**. That is expected, not an error. The setup prompt is still available there for upgrades, so receiving it does not mean pairing is needed.

| What you find | Do this |
| --- | --- |
| Connector and its profile exist, and the user confirms the row is this computer, on the intended Mac and agent, with the intended permissions | **Upgrade.** Install, skip pairing and keep the profile. |
| The user identifies the intended connector, but its profile is missing or they confirm its pairing was revoked or is no longer listed | **Recovery.** Confirm the intended Mac agent and the change before pairing with an unused profile name. |
| No ABridge connector and no `.key` files | **Setup.** Install, then pair as `grok`. |
| No ABridge connector, but one or more `.key` files | Show the user the profile names and ask which one, if any, this computer used with the intended agent. Reuse it only if they confirm that profile and its current row on the Mac: install, skip pairing and register that profile. If they confirm that none has a current pairing, use **Recovery**. If they are unsure, stop. |
| Several ABridge connectors, a different agent or an uncertain identity | **Stop** and ask the user. Do not register, test or pair anything yet. |

Each agent has one remote connection, even while paused. If another computer or account uses it, choose a new agent. Do not duplicate an agent: that copies permissions. Never revoke another computer just to finish setup. If a missing profile’s old device is still listed, leave it in place until the new connector has been verified and installed.

Leave every other connector, profile, pairing and account unchanged.

## Install on the Bot computer

Run this Bash block on Linux as the ordinary user for every setup, upgrade or recovery, before asking for a secret card. It first checks glibc and stops before downloading or writing anything if the version is unknown or older than 2.38. It then downloads the pinned installer, checks its SHA-256, and verifies GitHub-signed provenance for the Linux release. The last line of stdout is the absolute connector path. No GitHub login or sudo is needed.

```bash
(
  set -euo pipefail
  glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null) || glibc=
  if [[ ! $glibc =~ ^glibc\ ([0-9]+)[.]([0-9]+)$ ]] ||
    (( 10#${BASH_REMATCH[1]} < 2 || (10#${BASH_REMATCH[1]} == 2 && 10#${BASH_REMATCH[2]} < 38) )); then
    echo 'ABridge requires glibc 2.38 or later on the Bot computer. Nothing was downloaded.' >&2
    exit 1
  fi
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  cd "$dir"
  curl --disable -fsSL --proto '=https' --proto-redir '=https' --max-time 60 \
    https://raw.githubusercontent.com/rcanoff/abridge/v0.22.0/skills/abridge-setup/scripts/install.sh -o install.sh
  echo '589034015a2904b00af5d70b4f59043ffe01d676c8bac64ad8c12a10fa881021  install.sh' | sha256sum -c - >&2
  bash install.sh v0.22.0
)
```

On any failure **stop**. Never use an unsigned substitute, ignore verification, replace the system glibc, or run a command from a mirror. Reinstalling the binary does not require deleting keys.

## Pair (setup or recovery only)

Skip this section for a confirmed existing pairing. Otherwise, proceed only after installation succeeds. If the intended profile is missing but the Mac still lists the old device, have the user confirm its name and fingerprint and choose **Revoke…** for just that device before pairing that agent again. If uncertain, stop.

Verify the agent has **all app permissions off** and no remote connection before pairing. Choose **Add Agent → Grok Bot → Create Agent**, not **Grok CLI**. A new agent starts with no app access. A user can also expand **Set up Grok Bot** in an existing **Custom** agent’s **Connections** tab if both conditions hold. If there are existing permissions, use a new agent rather than changing them. Stop if the server is unavailable or **Pair Device…** is disabled.

1. Choose the profile name: `grok` for **Setup**, or an unused name such as `grok-2` for **Recovery**. Check that its `.key` file does not exist, with `test -e`. If it does, choose another name. Use the chosen name for `<profile>` below.
2. Choose a new field name for this attempt: `ABRIDGE_INVITATION_` followed by 12 freshly generated random ASCII uppercase letters or digits. The connector accepts 1 to 32 of these characters after the prefix. The name is public; the invitation value is secret. Never use a fixed name or one from an earlier attempt.
3. Before showing a card, have Grok’s secret storage confirm from names or other metadata that this name is unused, or use an operation that can only create a new entry. A random name or a blank-looking mask is not proof. If you cannot confirm it, or the field is already filled, **stop**. Never read, remap, reuse, rename, overwrite or replace an existing Vault entry or value, including an earlier `ABRIDGE_INVITATION`, and do not ask the user to do so.
4. Request that exact field name using a **new masked secure secret card**, not a chat message or a login form. Tell the user, in this order: confirm this is the intended Grok account; open the secure form and wait for its empty masked field; choose **Pair Device…** in the intended agent’s **Connections** tab on the Mac; check the agent name and name the device; choose **Copy Invitation** and paste only in the masked field. This one-use invitation expires within five minutes; Grok’s vault can retain the expired value. Never ask for a Mac bearer token or a permanent key.
5. After submission, run the verified absolute executable with `pair --from-env=ABRIDGE_INVITATION_<suffix> <profile>`, using the same field name. Pass only the name; Grok injects the value. Never expand, inspect, echo, remap or pass the value in a command, argument, file, URL, log or connector configuration. Keep the process running and read its stderr as it arrives. If the masked card or secure injection is unavailable, stop.
6. Show the **16-character fingerprint** from that running command immediately. The user enters it in the pairing window on the Mac, which compares it with the device asking to connect. They choose **Approve** only if it matches, and **Reject** if it does not. Wait for `Paired with ABridge.` and a successful exit before registration. Do not require another confirmation message if the command has already succeeded.

If the fingerprints did not match, stop. If the invitation expired or the user rejected the request for another reason, go back to step 1 with a new field name, a new card and a new invitation.

After pairing succeeds, the user may remove the Vault entry created for this pairing, identified by its exact field name. This is optional. Leave every other entry alone. Removing it does not revoke the pairing.

Use bare `pair --from-env <profile>` only for existing automation outside Grok Bot. It reads the fixed name `ABRIDGE_INVITATION`. Never fall back to it here.

## Register and check

Add **ABridge** through Grok Bot’s custom connector action, only after pairing succeeds or the user confirms an existing one. If a connector already exists, check its settings with the user rather than overwriting it. If manual setup is needed: **Connect apps → Add a custom connector → Command**. Use the actual absolute path printed above, without a shell or environment variables. Example for a home folder of `/home/bot`:

| Field | Value |
| --- | --- |
| Command | `/home/bot/.local/share/abridge-connect/v0.22.0/abridge-connect` |
| Argument 1 | `stdio` |
| Argument 2 | `grok`, or the profile name you confirmed or paired |

**Upgrade:** change only the Command to the newly verified path and restart the connector. Keep every argument and the existing profile. If there is no argument after `stdio`, leave it that way. Do not pair again or start a second connector.

**Recovery:** after pairing succeeds, confirm the new path and profile with the user, then update only the registration they identified. Add a connector only if there is none. Leave all older `.key` files in place.

If using manual setup, choose **Add plugin**. In the next message call only `abridge_get_skill_guide` with `{}` through this connector. Report whether it responded, not private records. Do not claim success on registration alone.

The agent’s **Connections** tab shows **Guide sent** when the Mac sends its reply. This does not confirm receipt, a live connection or a successful upgrade. Verify the result of the new call in Grok Bot before suggesting **Choose Permissions** on the Mac. If the call failed, follow the recovery instructions below and test again. The guide works without app access. Only the user chooses what to share.

## Common mistakes

- **Mismatched fingerprint:** have the user reject it, then stop. Do not retry. Investigate before another attempt.
- **Expired invitation:** choose a new unused field name and ask for a new masked card first, then have the user start a new pairing and copy a fresh invitation.
- **Selected invitation field is missing or empty:** stop. Check whether secure field injection is supported. Never look for the value elsewhere. Once the problem is resolved, start over with a new name, masked card and invitation.
- **No masked card, no way to confirm an unused field name, or Command connectors are blocked:** stop. The Grok plan or team policy may not allow it. Do not use chat or a terminal instead.
- **glibc is unknown or older than 2.38:** stop. The connector cannot run on this Bot computer. Do not ask for a card or change an existing connector.
- **Guide call failed after pairing:** check the Command path and arguments and the device’s row on the Mac, then restart the connector. Do not pair again.
- **Profile in use:** stop. Ask the user to identify the intended registration. Never close another connector, overwrite a key or start a duplicate.
- **Permissions changed:** the connector reconnects and requests a fresh tool list. If the list is stale, refresh the connector’s tools or restart it. Do not pair again.
- **No Pair Device… button:** the agent already has a remote connection, or remote access or the server is off. Read the **Connections** tab before changing anything. Do not revoke a working pairing to get the button back.
- **Disconnected:** check the Mac is awake, then have the user read this computer’s row in the agent’s **Connections** tab. **Listening for this device** means the Mac is ready, not that this computer is connected. **Paused. This device can’t connect.** means the user must choose **Resume**; ask first. Restarting the connector does not resume a paused device. If remote access is off, ask before having them turn it on. Check the command path and arguments. After an extended outage, restart the connector. Do not replay an interrupted write or send.
- **Device missing after a Mac upgrade:** ABridge keeps one remote connection per agent. Have the user choose an agent with no remote connection, then follow **Recovery**.
- **Remove or change Macs:** choose **Revoke…** on this computer’s row in the agent’s **Connections** tab on the original Mac first. Then remove the connector in Grok. Removing or disconnecting it in Grok does not revoke a device key.
