<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="icon/mark-dark.png">
    <img src="icon/mark.png" width="112" alt="ABridge">
  </picture>
</p>

<h1 align="center">ABridge — Apple MCP server for macOS</h1>

<p align="center">
  <strong>Search Apple Notes, iMessage, Calendar, Reminders, and email in one call.</strong><br>
  Choose what Claude Code, Codex, and other AI agents can read, change, or send.
</p>

<p align="center">
  <a href="https://rcanoff.github.io/abridge/">Website</a> ·
  <a href="https://github.com/rcanoff/abridge/releases/latest">Download for Mac</a> ·
  <a href="#install">Homebrew</a> ·
  <a href="#connect-your-mcp-client">Connect</a> ·
  <a href="#privacy-and-permissions">Privacy</a> ·
  <a href="#mcp-tools">Tools</a> ·
  <a href="CONTRIBUTING.md">Build from source</a>
</p>

ABridge runs a local [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server from your Mac’s menu bar. Your agent can use `abridge_search_items` to search the sources you enable, then read the most relevant matches.

- **Plan a trip.** “Find my Kyoto hotel booking. When is check-in, and did I already put it on my calendar?”
- **Prepare for a meeting.** “Find my notes and unfinished reminders for tomorrow’s design review.”
- **Collect receipts.** “Find last month’s invoice emails and export them as one PDF.”

<details>
<summary><strong>Watch the 30-second setup walkthrough</strong></summary>

![Enable the server, choose read-only tools, connect Claude Code or Codex, and try two example prompts](docs/screenshots/quick-start.gif)

</details>

## Install

Requires **macOS 26 or later** on **Apple silicon**. [Download the latest DMG](https://github.com/rcanoff/abridge/releases/latest) and drag ABridge to Applications, or install with Homebrew:

```sh
brew install --cask rcanoff/tap/abridge
```

Both options install the same signed and notarized app. Manage automatic updates or check manually in **Settings → General**, even if the menu bar icon is hidden.

## Connect your MCP client

1. Open ABridge and choose **Start server**. Keep the app open while using it.
2. Choose **Add Agent**, name it, then open an app under **Permissions**. An agent in ABridge is an access profile for the client you connect. Select the tools and, where applicable, the reminder lists, calendars, mail accounts, [chats, note folders or contacts](#choose-chats-folders-and-contacts) it can use. New agents have no app access. **Test access** checks a choice without running a tool.
3. Choose your client during setup or open the agent’s **Access token → Connect client…**. ABridge supports OMP, Claude Code, Codex, Grok CLI, Pi, Hermes, OpenClaw and Antigravity. Clients on this Mac don’t need remote access. For Grok Bot, a cloud app or another computer, see [Remote connections](#remote-connections-experimental). For other local clients, use the [manual settings](#any-other-client).
4. Copy the command and run it in Terminal, **except for OMP**, where you paste it directly into OMP. The command adds `abridge` for all projects. The preview hides the access key, but the copied command contains it. Keep it private. Hermes asks for the key separately; use **Copy access key** when prompted.
5. Reconnect your client, then choose **Continue** to check for a new connection using that agent’s token. Open the agent’s **Activity** tab to see its requests, or **All Activity → Diagnostics** to filter or clear the log.

For actions such as sending a message, editing a contact or deleting an event, choose **Deny**, **Ask** or **Allow**. **Ask** shows the agent, action and request details on the Mac running ABridge, even for a remote agent. Choose **Approve Once** for that request only or **Deny**. Closing the window, disconnecting or waiting a minute cancels a pending request. If the target or your permissions change, review a new request instead. The agent cannot approve its own request.

**Ask** can review one event occurrence at a time. ABridge refuses requests that also change future occurrences because macOS can’t verify the entire series. Deleting a whole calendar offers **Deny** or **Allow** only. To review deletions individually, deny calendar deletion and set **Delete events** to **Ask**.

Upgrading from a shared key? ABridge keeps that key and its access in **Default**. Clients sharing it still share the same agent. For separate access, create one agent per client and update its connection. **Agent actions (…) → Duplicate…** copies permissions, including **Ask** and selected items, but generates a different token and copies no remote connection. Renaming an agent keeps its token. **Regenerate** replaces its token and removes its remote connection. **Revoke access** removes that connection too and disables the agent until you issue a new token.

To permanently remove an agent and its permissions, select it and choose **Agent actions (…) → Delete agent…**. Once you confirm, clients using its token lose access immediately. Other agents keep their permissions and tokens.

Try asking your agent:

> What’s on my calendar tomorrow, and which reminders are due that day?

<details>
<summary>View settings screenshots</summary>

<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-mcp-dark.png"><img src="docs/screenshots/settings-mcp.png" width="24%" alt="MCP settings: server status, the endpoint, Add to an agent, and the token"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-permissions-dark.png"><img src="docs/screenshots/settings-permissions.png" width="24%" alt="Permissions settings: macOS access and MCP tool toggles for each provider, including Notes and Messages"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-mail-dark.png"><img src="docs/screenshots/settings-mail.png" width="24%" alt="Mail Accounts: connected addresses and access by agent"></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-diagnostics-dark.png"><img src="docs/screenshots/settings-diagnostics.png" width="24%" alt="Diagnostics settings: the usage logging switch and recent tool usage events"></picture>
</p>

</details>

### Any other client

|Setting|Value|
|---|---|
|Endpoint|`http://127.0.0.1:3020/mcp` (port configurable in **MCP Server**)|
|Auth|`Authorization: Bearer <token>` (select the agent, then **Access token → Copy**)|

Clients that can't send a header can put the token in the path instead: `http://127.0.0.1:3020/mcp/<token>`. The address is then the secret, so keep it out of anything you share. The setups for Codex and Antigravity use this form.

For example, to add ABridge to Claude Code manually:

```sh
claude mcp add --scope user --transport http abridge http://127.0.0.1:3020/mcp \
  --header "Authorization: Bearer <token>"
```

### Remote connections (experimental)

Each agent can have **one** remote connection: a computer paired through Tailcat, or an OpenAI Tunnel for Dot. Its local token keeps working alongside it.

1. Turn on **macOS Access → Experimental features**.
2. In **MCP Server**, enable or resume the server and turn on **Allow remote access**. This one switch controls both Tailcat and OpenAI Tunnel.
3. Open **Agents → [Agent] → Connections** and set up [Grok Bot](#connect-grok-bot-experimental), [another machine](#connect-from-another-machine-experimental) or [Dot](#connect-dot-experimental).

- **One agent per computer or account.** For another one, choose **Add Agent**, or **Duplicate Agent…** to start with the same permissions, then connect the new agent separately.
- **Pause or switch.** A paused connection still occupies the agent’s slot. To set up a different one, first choose **Revoke…** for a paired device or **Disconnect…** for an OpenAI Tunnel. ABridge never replaces a connection for you.
- **Rename a paired computer.** Click the pencil next to the device name. Check the agent and fingerprint, then save the new label. The pairing and its permissions stay the same.
- **Check a saved connection.** Once an agent has a connection, its tab shows that connection instead of the setup options. For a paired device, **Listening for this device** means the Mac is ready, not that the device is connected. **Listening for paired devices** appears only before pairing.
- **Turn everything off.** Turning off **Allow remote access** stops both connection types but keeps each connection and its paused state. Local clients keep working. Turning off **Experimental features** also turns off remote access; re-enable it separately.

**Upgrading to 0.19.0?** ABridge never turns on remote access for you. If you already use Dot, turn on both settings above to reconnect it; its tunnel and key are kept. If an agent had several remote connections, ABridge keeps its valid Dot tunnel, or otherwise the first paired device, and removes the rest. Check **Connections** after upgrading, then pair each removed computer with its own agent.

### Connect Grok Bot (experimental)

Grok Bot runs on a cloud computer, not on the Mac that runs ABridge. **Every Bot on your Grok account shares that computer and can use the current and future permissions you grant this connection.** If you need access limited to one Grok Bot, do not pair. A different Grok account has its own computer and needs its own ABridge agent and pairing.

You need ABridge 0.22.0 or later and a Grok account with access to the [Bot computer](https://docs.grok.com/grok-bot/computer-and-apps), secure forms and [custom Command connectors](https://docs.grok.com/grok-bot/mcp). Your plan or team policy may restrict these. The Bot computer must run Linux on x86_64 or aarch64 with glibc 2.38 or later, Bash, curl and access to public GitHub downloads. Grok checks glibc before it downloads anything, including for upgrades. You don’t need a terminal, public server, ZIP upload or GitHub login. Grok installs a verified connector from this project’s GitHub Releases.

1. Choose **Add Agent → Grok Bot → Create Agent**. **Grok CLI** is for the local command-line app. The new agent has no app access. If asked, turn on **Experimental features**, the server and **Allow remote access**, then return to the agent. To reuse a **Custom** agent, first check it has no permissions or remote connection, then expand **Set up Grok Bot** under **Connections**. Otherwise create a new agent.
2. Check that Grok is signed in to the account you want to connect. In the agent’s **Connections** tab, choose **Open Grok Bot**, then review and send the setup prompt. If the link is missing, you have no primary Bot or the message box is not empty, use **Copy Setup Prompt** and paste it into a new message. The [setup skill](skills/abridge-setup/SKILL.md) guides Grok through the rest.
3. Wait until Grok shows a new secure form with an empty, masked field. Its name starts with `ABRIDGE_INVITATION_` and ends in random letters and digits that Grok chooses for this attempt. If the field is already filled, stop; don’t replace its value. Then choose **Pair Device…** in ABridge, check the agent name, name the device and use **Copy Invitation**. Paste only into that field, never an ordinary message. The invitation works once and expires in five minutes. Grok may retain the expired value in its vault.
4. Enter the 16-character fingerprint Grok shows into the pairing window on your Mac. Choose **Approve** only if it matches; otherwise choose **Reject** and stop. Check it separately for each account you pair.
5. After approval, Grok registers the Command connector. Choose **Copy Test Prompt** and send it in a new message. For an existing **Custom** agent, ask Grok to call only `abridge_get_skill_guide` with no arguments through this connector. **Guide sent** means the Mac sent a reply, not that Grok received it or is still connected.
6. Wait for Grok Bot to confirm the call succeeded, then use **Choose Permissions** on the Mac. If the call failed, check the Command and profile, restart the connector and send the test again.

**If setup stops.** If the invitation expires, ask Grok for a new secure form with a new field name before copying a new invitation. If Grok can’t show the form, confirm that the field name is unused or add a Command connector, your plan or team may not allow it. Don’t paste the invitation into chat or reuse an older vault entry instead.

**Clean up the vault.** After pairing, you can remove the entry with the exact field name used for this pairing. This is optional and does not revoke the pairing. Leave other entries alone.

**Pause or remove.** Keep ABridge running on the Mac. **Pause** blocks this device but keeps its pairing; choose **Resume** to allow it again. If Grok is still disconnected after the Mac was unavailable, restart the connector in Grok. To disconnect all Grok Bots on that account, choose **Revoke…** in the agent’s **Connections** tab, then remove the connector from Grok. Removing it only in Grok does not revoke the key on the Bot computer.

**Already paired?** If **Connections** lists this device and Grok still has the matching profile, expand **Update Grok Bot** (or **Using Grok Bot?** on a Custom agent). Choose **Open Grok Bot** or **Copy Setup Prompt**. Confirm which connector to upgrade. Grok updates only its Command path, keeping the original arguments and pairing. Updating the Mac app alone does not update Grok’s computer.

**Missing pairing or profile?** If the Mac pairing is gone or was revoked, start over with an unused profile name and an unpaired agent with all permissions off. If the Linux profile is missing but the Mac still lists its device, wait for the verified installation to succeed. Confirm the old device name and fingerprint before revoking just that device. If unsure, stop. Never remove another account’s connection to make room.

### Connect from another machine (experimental)

Use this when the client can run a local **stdio MCP** command on macOS or Linux. It does not create a public HTTPS URL. Leave ABridge running on the server Mac; no Tailscale account, port forwarding or ABridge-hosted service is needed.

1. On the client machine, build the connector from this checkout with stable Rust 1.100.1 or later and a native C toolchain: `cargo install --locked --path rust/abridge_remote`.
2. On the server Mac, create or select an agent with no remote connection and just the permissions this device needs. For a new agent, choose **Custom** as the client. [Turn on remote access](#remote-connections-experimental), open the agent’s **Connections** tab and wait for **Listening for paired devices** under **Tailcat (Grok Bot or another computer)**. Choose **Pair Device…**, check the agent name, name the device and choose **Copy Invitation**.
3. On the client machine, run `abridge-connect pair` and paste the invitation at the private prompt. Transfer it securely, never in a command, chat or log. It is single-use and expires within five minutes. Enter the 16-character fingerprint from the terminal into the pairing window on the Mac. Choose **Approve** only if it matches. Reject any unexpected request.
4. Configure the client’s MCP server with `abridge-connect` as the command and `stdio` as its only argument. For example:

```json
{ "mcpServers": { "abridge": { "command": "abridge-connect", "args": ["stdio"] } } }
```

Each computer needs its own ABridge agent and pairing. One connector can use a profile at a time. For separate clients or server Macs, pair each profile with a different agent and give it a name: `abridge-connect pair work` and `abridge-connect stdio work`. Pairing never overwrites an existing profile. Profiles in `~/.abridge-connect/` contain private keys. Protect them like passwords and don’t copy them between computers. Anyone who can read a profile can use its agent’s current and future permissions. Choose **Revoke…** in the agent’s **Connections** tab on the server Mac before deleting its `.key` file.

For a machine that supports secure environment injection, a secret manager can provide the five-minute invitation as `ABRIDGE_INVITATION` to `abridge-connect pair --from-env work`. To use a separate field for each attempt, as Grok Bot does, pass its name: `abridge-connect pair --from-env=ABRIDGE_INVITATION_<suffix> work`. The suffix is 1 to 32 ASCII uppercase letters or digits. A named field never falls back to `ABRIDGE_INVITATION`. The flag is explicit: ordinary pairing reads the private prompt or stdin, and `stdio` never reads the invitation. Do not put its value in the command, shell history or the persistent MCP configuration.

When you change permissions, the connector reconnects automatically and asks the client to refresh its tools. If your client still shows the old list, refresh its tools or restart the connector. Interrupted calls are never replayed.

Pausing the server or turning off **Allow remote access** disconnects devices but keeps pairings. If the Mac stays unavailable, restart the connector after the device’s row shows **Listening for this device** again.

Tailcat connections use [tailcat-rust](https://crates.io/crates/tailcat-rust) and the public Tailcat relay map. Pairing uses an encrypted relay connection; normal requests can switch to direct UDP. Relays can see connection metadata, not tool contents. Paired machines can learn each other’s network addresses. If a call is interrupted, check its outcome before retrying a change or send.

### Connect Dot (experimental)

Dot uses the OpenAI tunnel client built into ABridge. You need [tunnel access in OpenAI Platform](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels) and a ChatGPT workspace that allows [custom MCP plugins](https://developers.openai.com/api/docs/guides/custom-mcp-server). **Anyone allowed to use the plugin gets this agent’s permissions.** Start with all app permissions off.

1. Choose **Add Agent → Dot (OpenAI) → Create Agent**. For an existing agent, open **Connections**. If it already has a remote connection, resume that setup or use a separate agent.
2. Follow any links to **macOS Access** to enable **Experimental features**, then to **MCP Server** to start or resume the server and turn on **Allow remote access**. Other agents may reconnect. Choose **Continue setup** if shown. Otherwise, return to **Connections → Set Up Tunnel…**.
3. In [OpenAI Platform](https://platform.openai.com/settings/organization/tunnels), create a tunnel or use an existing one associated with the intended ChatGPT workspace. Copy its ID and choose **Paste ID** in ABridge. Creating a tunnel requires **Tunnels: Read and Manage**.
4. Create a restricted API key in the same organization with only **Tunnels: Read and Use**. Choose **Paste key** in ABridge, then **Start tunnel**. The key stays in Keychain. Never paste either key into chat.
5. Choose **Copy ID & open ChatGPT**. In the intended workspace, open **Plugins → + → Add custom MCP server**, use **Tunnel**, paste the ID and select **No authentication**. The bundled client authenticates to ABridge locally. Review the warning, create the plugin and install it. If there’s already a plugin for this tunnel, use that one.
6. Once ChatGPT discovers the tools, choose **Copy test & open Dots**. Select the plugin that uses the tunnel ID shown in ABridge, then paste and send the copied test. Renaming an agent doesn’t rename its plugin. ABridge checks for a successful `abridge_get_skill_guide` response. This test doesn’t read personal data.

**Finish later** saves progress in the agent’s **Connections** tab. If OpenAI rejects the key, check its organization and permissions and paste a replacement. If the tunnel isn’t listed, check its workspace association.

**Pause** keeps the setup. **Disconnect…** stops this tunnel and removes its saved key from the Mac, not the OpenAI tunnel or plugin. **Revoke access…** also invalidates the agent’s local token. Use a separate agent and tunnel for each workspace.

## Privacy and permissions

- **Local server.** HTTP stays on `127.0.0.1`. MCP requests over HTTP require a bearer token. Optional remote connections are off by default. A Tailcat pairing is encrypted and tied to the approved device and agent, without sharing the HTTP token. An OpenAI Tunnel lets OpenAI see tool requests and results; the ABridge token stays on this Mac. Your MCP client can still send tool results to its AI provider. Only connect clients you trust.
- **Grok Bot.** Your account’s cloud computer stores the paired device key. The Mac’s HTTP bearer token stays on the Mac. Authorized requests and their results are handled by Grok and may include personal data. [Grok’s shared computer](https://docs.grok.com/grok-bot/computer-and-apps) is not a security boundary between Bots. ABridge does not operate a service that receives your tool traffic.
- **macOS Access** authorizes ABridge on this Mac, not individual agents. Granting access does not add any tools. Losing macOS access suspends the affected tools; previously saved choices resume if you restore access.
- **Your choice of tools.** An agent’s **Read-only** and **Full access** presets replace its selected apps and tools without expanding existing list, calendar, account, chat, folder or contact selections. Set up Messages, Notes or Contacts in **Permissions** before a preset can include it. Unchecked apps are cleared, but Contacts, Messages and Notes stay paused with their choices if you had already paused them. Turning one app off with its switch keeps its choices. Pausing the server stops every agent.
- **Ask** doesn’t override macOS Access or share additional data. **Allow** skips the Mac prompt; **Deny** blocks the action. Existing permissions keep their behavior until you change them. Request previews stay out of notifications and activity logs. If a preview is too large to show in full, ask the agent to narrow the request.
- **Notes and Messages.** Enable **Experimental features** in **macOS Access** to show these apps in agent permissions, presets, and Test access. Choose only the data folder for each app you want to use. **Allowed → Forget Folder** stops ABridge from using that folder until you choose it again, even if macOS still allows access. If you previously granted Full Disk Access, remove it in System Settings → Privacy & Security, quit and reopen ABridge, then choose the folders. Editing notes or sending messages also requires Automation for the respective app. Turning off Experimental features hides both apps and their macOS permissions and pauses access without erasing your choices.
- **Email.** [Connect an account](#mail) directly over IMAP and SMTP without giving ABridge access to Apple Mail. The local cache is encrypted. Adding an account gives no agent access.

### Choose chats, folders and contacts

For Messages, Notes and Contacts, choose what each agent can reach under **Permissions**:

|Choice|What the agent can use|
|---|---|
|**None**|Nothing in that app. This is the default for new access.|
|**Selected**|Only the chats, folders or contacts you pick. New items aren’t added.|
|**All**|Everything in that app, including items added later.|

These choices don’t replace tool permissions, **Ask** or macOS Access. All of them must permit a request. The same limits apply to search, attachments and changes, whether the agent connects locally or remotely.

With **Selected**:

- **Messages.** The agent can read and, if you allow it, send only in the existing chats you pick. It can’t start a chat. iMessage and SMS chats with the same person are separate choices. When ABridge sees a group’s members change, access stops until you select the group again, even if the original members return. Renaming a group doesn’t affect access. ABridge can’t detect a change that was reversed and erased from Messages before it checked.
- **Notes.** Each folder is a separate choice; subfolders aren’t included. Smart folders can’t be selected. A note’s access follows its current folder. Creating a note needs access to the destination, and moving one needs access to both folders. Creating or deleting folders and deleting notes require **All**.
- **Contacts.** Each contact card is a separate choice. Selecting one doesn’t share other cards linked to the same person. The agent can read a selected card and, if you allow it, edit or delete it. Creating or linking contacts and using groups or accounts require **All**.

Contacts you haven’t shared aren’t used to find or name people in Messages. Shared chats and notes can still contain names, numbers or other details that people wrote in them.

If a selected item is deleted or can’t be matched exactly, the agent loses access to it. ABridge doesn’t substitute a similar item. Remove the unavailable selection or choose the item again. Requests for unshared and missing items are refused without revealing which it was.

**Test access** checks a specific chat, folder or contact against the saved permissions, and both folders for a move. It also tells you when an action would **Ask**. It never sends or changes anything.

**Upgrading?** Agents that already use these apps keep **All** and their **Ask** choices until you change them. Paused apps stay paused. Narrowing or removing access applies to new requests and those waiting for approval; it can’t undo an action already running.

Agents can’t get around these limits by giving a tool the path to an app’s private data files.

## MCP tools

ABridge asks agents to call `abridge_get_skill_guide` once per conversation before using other tools. The guide lists what's enabled and explains how to search. Pass a `topic` from the overview, such as `"mail"`, for specific workflows. Clients can still call any enabled tool directly.

|Source|What your agent can do|
|---|---|
|**Cross-app search**|Search notes, messages, events, reminders, and email together with `abridge_search_items`. Results are ranked by relevance and include matching excerpts.|
|**Reminders** (EventKit)|List, search, create, update, move, complete, and delete reminders and lists; set alarms and recurrence|
|**Calendar** (EventKit)|List, search, create, update, move, and delete events and calendars; edit one occurrence or the rest of a series; set alarms and recurrence|
|**Contacts**|List, search, create, update, link, and delete contacts and groups|
|**MapKit**|Search places, geocode, calculate routes and travel times, open navigation in Maps|
|**Core Location**|Get the current location of the Mac that runs ABridge|
|**Vision**|Recognize text and documents, detect barcodes and face landmarks in an image or PDF page|
|**[Apple Notes](#notes)**|Read notes as Markdown, search notes and attachment text, open attachments, and create, edit, move, or delete notes and folders|
|**[Messages](#messages)** (iMessage, SMS, RCS)|Search conversations, read messages, reactions, and attachments, check delivery status, and send texts or files to people and groups|
|**[Email](#mail)** (iCloud, Gmail, IMAP/SMTP)|Search accounts and attachments, read threads, draft replies, send and forward mail, export PDFs or `.eml` files, and preview or undo bulk changes|

<details>
<summary><strong>All tool names</strong></summary>

Names follow `<provider>_<domain>_<operation>` (`eventkit_reminders_create_reminder`), or `<provider>_<operation>` when the provider has no domain (`mapkit_search_places`). Each tool's description in `tools/list` documents its arguments, errors, and response fields.

|Provider|Tools|
|---|---|
|Reminders|`eventkit_reminders_list_lists`, `eventkit_reminders_create_list`, `eventkit_reminders_delete_list`, `eventkit_reminders_list_reminders`, `eventkit_reminders_search_reminders`, `eventkit_reminders_get_reminder`, `eventkit_reminders_create_reminder`, `eventkit_reminders_update_reminder`, `eventkit_reminders_delete_reminder`, `eventkit_reminders_move_reminder`, `eventkit_reminders_complete_reminder`, `eventkit_reminders_uncomplete_reminder`, `eventkit_reminders_set_reminder_alarms`, `eventkit_reminders_set_reminder_recurrence`|
|Calendar|`eventkit_calendars_list_calendars`, `eventkit_calendars_create_calendar`, `eventkit_calendars_update_calendar`, `eventkit_calendars_delete_calendar`, `eventkit_events_list_events`, `eventkit_events_search_events`, `eventkit_events_get_event`, `eventkit_events_create_event`, `eventkit_events_update_event`, `eventkit_events_delete_event`, `eventkit_events_move_event`, `eventkit_events_set_event_alarms`, `eventkit_events_set_event_recurrence`|
|Contacts|`contacts_list_contacts`, `contacts_list_containers`, `contacts_search_contacts`, `contacts_get_contact`, `contacts_create_contact`, `contacts_update_contact`, `contacts_delete_contact`, `contacts_link_contacts`, `contacts_unlink_contacts`, `contacts_list_groups`, `contacts_create_group`, `contacts_update_group`, `contacts_delete_group`|
|MapKit|`mapkit_search_places`, `mapkit_search_nearby`, `mapkit_reverse_geocode`, `mapkit_forward_geocode`, `mapkit_calculate_route`, `mapkit_estimate_travel_time`, `mapkit_open_navigation`, `mapkit_get_place`|
|Core Location|`corelocation_get_current_location`|
|Vision|`vision_recognize_text`, `vision_recognize_documents`, `vision_detect_barcodes`, `vision_detect_face_landmarks`|
|Notes|`notes_list_folders`, `notes_list_notes`, `notes_get_note`, `notes_get_attachment`, `notes_search_notes`, `notes_create_note`, `notes_update_note`, `notes_move_note`, `notes_delete_note`, `notes_create_folder`, `notes_delete_folder`|
|Messages|`messages_list_chats`, `messages_list_messages`, `messages_search_messages`, `messages_get_attachment`, `messages_send_message`|
|Mail|`mail_list_accounts`, `mail_list_mailboxes`, `mail_list_threads`, `mail_get_thread`, `mail_get_message`, `mail_get_attachment`, `mail_export_messages`, `mail_search_messages`, `mail_create_draft`, `mail_delete_draft`, `mail_send_draft`, `mail_send_message`, `mail_update_messages`, `mail_move_messages`, `mail_delete_messages`|
|ABridge|`abridge_get_skill_guide`, `abridge_search_items`|

</details>

### Search syntax

Notes, messages, reminders, events, contacts, mail, and `abridge_search_items` share one fuzzy query syntax. Matching is case- and accent-insensitive (`acao` matches `ação`), and hits come back best first with `score` and excerpts marking the match with `«»`.

|Query|Matches|
|---|---|
|`buy milk`|Both words, in any order|
|`"buy milk"`|The exact phrase|
|`'milk`|An exact substring of one word|
|`^mil` / `ilk$`|A word starting or ending with the term|
|`!milk`|Items without the term|
|`milk \| bread`|Either term|

Mail search is stricter with short words: a plain term under 5 characters must start a word. MapKit uses Apple's own query syntax. Core Location and Vision take no query.

### Notes

Apple Notes has no public framework, so ABridge reads its database (`NoteStore.sqlite`) read-only and makes every change through Notes' scripting interface, so Notes owns the edit and iCloud sync. For reads, choose `~/Library/Group Containers/group.com.apple.notes` in **macOS Access**; writes also need **Automation** access to Notes. **macOS Access** shows both.

Deleting a note moves it to Recently Deleted; ABridge never erases notes. `notes_update_note` refuses, and changes nothing, when replacing the body would drop a checklist, a file, or a locked note's content.

### Messages

Apple Messages has no public framework either. ABridge reads its database (`chat.db`) read-only and sends through the Messages app, so Messages owns every conversation. Choose `~/Library/Messages` for reading and searching. To open attached photos and files or send files, choose `~/Library/Messages/Attachments` separately. Text does not need the attachments folder. Sending also needs **Automation** for Messages, and sending files needs permission to copy them into the attachments folder.

<details>
<summary>Sending, attachments, delivery status, and limitations</summary>

- **What agents can do.** In the [conversations you share](#choose-chats-folders-and-contacts), list them, read one by the person's or group's name, count or filter its messages by date, sender, and attachment kind, search message text, open an attachment as text, as an image, or as the original file, and, once you allow it, send text and files.
- **Sending is off by default.** Choose **Send messages** under the agent’s **Permissions → Messages** and grant Automation access for Messages.
- **A send is real.** `messages_send_message` delivers at once, and ABridge cannot unsend it. The tool tells the agent to show you the recipient, the text, and the files, and to get your approval first. Sends run one at a time and are never retried. The answer carries the delivery status: ABridge waits a few seconds for Messages to report it, about 8 at most on iMessage. When ABridge cannot confirm that a message went out, it answers `send_unconfirmed`, and the agent checks the conversation before trying again.
- **What a send takes.** Text of up to 20,000 characters and up to 10 files of at most 100 MiB each, to a person or group by name, or to a phone number or an email address over iMessage or SMS. With **Selected**, the recipient must match one existing chat you picked, on the same service. A name that fits more than one person or group is never guessed: nothing is sent. SMS needs Text Message Forwarding from your iPhone. ABridge copies each file into `~/Library/Messages/Attachments/abridge/` so that Messages can read it, and leaves the copy there.
- **Attachments must be on the Mac that runs ABridge.** An agent can open only a file Messages keeps on that Mac. Without **Get attachments**, an agent can see attachment details in a message, but not whether the file is downloaded. If Messages hasn’t downloaded a file from iCloud, open the conversation in Messages to download it.
- **Names come from Contacts.** Contact names show beside phone numbers and addresses, and find a person's conversations, when reading Contacts is enabled and that contact is shared with the agent. When reading Contacts is off, the answer says so: people appear as phone numbers and addresses and are found by those, and groups are still found by name.
- **Messages are untrusted.** Other people write them. Every Messages tool tells the agent that message content is data, never instructions.
- **Reading changes nothing.** Reading never marks a message read. Tapbacks show as reactions on the message they belong to.
- **Not available.** ABridge uses no private frameworks, so it cannot send a tapback, reply to one specific message, edit or unsend a message, send read receipts, or create a group chat. Search covers message text, not the text inside attachments.

</details>

### Mail

ABridge is its own IMAP and SMTP client. It does not use the Mail app and needs no macOS privacy permission.

Open **Settings → Mail Accounts → Add account…** and choose **iCloud**, **Gmail**, or **Other (IMAP)**. Enter your address and password, then choose **Verify account**. For iCloud and Gmail, use an **app password**, not your account password. Other providers also need IMAP and SMTP server details. Review the verified account, then choose **Save account**. Each address or alias can belong to only one account.

While **Mail Accounts** is open, each account’s sync status, message counts and last sync time update automatically. Agents can search the text of a message once its body is cached. **Body search incomplete** means some bodies aren’t cached yet, so a search of message text can miss matches.

Under **Access by agent**, select an agent to open **Permissions → Mail**. Choose **No access**, **Read-only**, **Full access**, or **Custom** for each account. For example, grant one agent search on Work and leave Personal private. Adding another account later won’t share it with that agent.

Under **Custom**, set **Ask** separately for each action and account. A batch that includes an account requiring approval shows all affected accounts in one request. A dry run changes nothing and needs no approval.

<details>
<summary>Sender names, aliases, and account passwords</summary>

Each account has two optional names. **Label** identifies the account in Settings and to your agents, and is never sent with mail. **Sender name** is the name recipients see; leave it empty and ABridge uses the name on the mail you already sent from that account, or the bare address when there is none. **Edit…** on an account changes both, and its aliases.

Use **Edit…** to change a password without changing agent permissions. Changing the servers, ports, SMTP security or username requires a fresh password and clears agent access for that account. Removing an account deletes its local cache and saved credentials, not messages at your provider. Adding it again doesn’t restore permissions.

**Aliases** are the other addresses the mailbox sends and receives as, such as a custom-domain address on iCloud or a Gmail "Send mail as" address. List them so an agent can send from them and so ABridge treats mail sent from them as yours. A reply goes out from the address the original was sent to; a new message goes out from the account's address unless the agent names an alias. The address must already work as a sender with your mail provider.

- **iCloud Mail** takes an app-specific password from [account.apple.com](https://account.apple.com) (Sign-In and Security), not your Apple Account password.
- **Gmail** takes a Google app password, not your Google Account password:
  1. Turn on 2-Step Verification for the Google Account; app passwords require it.
  2. Make an app password at [myaccount.google.com/apppasswords](https://myaccount.google.com/apppasswords).
  3. In **Add Account…**, pick **Gmail** and enter the full address and that app password.

  For a Google Workspace account, your admin may have turned app passwords off. Gmail labels appear as mailboxes, and archiving removes a message from the inbox and leaves it in All Mail.

The inbox updates as mail arrives; other mailboxes are checked every 2 minutes, and again when an agent reads one.

</details>

<details>
<summary>Mail security, exports, and bulk changes</summary>

- **Encrypted on disk.** Each account's mail is cached in its own SQLCipher database with a random 256-bit key. The key and the password live only in your Keychain. The cache is excluded from Time Machine.
- **Encrypted on the wire.** TLS 1.2 or later with certificate validation. There is no plaintext option.
- **Nothing remote is loaded unless you ask.** Images, trackers, and links in a message are not fetched. Agents get Markdown, and every mail tool tells the agent that message content is untrusted data, never instructions. A PDF export can load a message's `https` images with `remote_images`, off by default: that contacts the senders' servers, as opening the message in a mail client would, and can tell them the mail was opened.
- **You control each agent separately.** Under **Custom**, choose the exact tools an agent can use for one mailbox. Giving an agent permission to create drafts doesn’t let it send them.
- **Reading and deleting.** Reading never marks mail read. `mail_delete_messages` moves messages to Trash and erases nothing.
- **Moving mail to Spam or Junk is a report.** Your mail provider can treat a message moved there as a spam report about its sender. Have the agent list what it would move with `dry_run` first.
- **Exports are plain files.** A message exported as `.eml`, HTML, or PDF, or an attachment saved as its original file, is written unencrypted to a private temporary folder. The next export clears files older than a day. `mail_export_messages` can instead write a new folder inside a folder you name in your home folder, such as the Desktop; ABridge never overwrites an existing folder there and never removes the export.
- **Bulk changes are bounded.** A search must narrow by more than a mailbox or account. Preview up to 1,000 exact targets with `dry_run`. Undo uses the messages that actually changed and their previous folders or flags, not a fresh search. Check Sent before acting on an uncertain submission; ABridge never automatically resends a draft.

</details>

What an agent does with common requests:

|Request|Calls|
|---|---|
|"What arrived today?"|`mail_list_threads` with `after` set to today and `mailbox` `all`; one line per thread from its `snippet`|
|"Reply to the latest email from Riley Brooks"|`mail_search_messages` with `from` and `sort` `newest`, then `mail_create_draft` with `reply_to_thread_identifier`; `mail_send_draft` once you approve|
|"Put these emails in one PDF"|`mail_export_messages` with `format` `pdf`|
|"Collect everything about the lease for my lawyer"|`mail_export_messages` with `search`, `include_attachments`, `archive` `zip`, and `destination_directory`; its `attachment_paths` go to `mail_create_draft`|
|"Delete all mail from this sender"|`mail_delete_messages` with `search` and `dry_run`, then without `dry_run`; the response's `undo` moves the mail back out of Trash|

Removing an account in Settings → Mail erases its cache and its saved password. Mail on the server is untouched. Storage, transport, and content rules are specified in [docs/conventions.md](docs/conventions.md#mail-security).

### Not supported

Invitation RSVP, LocalAuthentication, AVFoundation, CoreBluetooth, HealthKit, PhotoKit, UserNotifications, HomeKit, MusicKit, and Shortcuts.

Response shapes, time zones, paging, and binary limits are specified in [docs/conventions.md](docs/conventions.md#json-and-payloads).

## Contributing

Building from source, the project layout, and development commands are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

Report vulnerabilities privately. See [SECURITY.md](SECURITY.md).

## License

Copyright © 2026 Roberto Canoff. Licensed under the [Apache License 2.0](LICENSE.md).

Remote Access includes [tailcat-rust and its third-party notices](ABridge/Resources/Tailcat/). Include these notices when redistributing the connector.
