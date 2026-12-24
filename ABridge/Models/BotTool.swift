struct BotTool: Identifiable, Hashable {
    let id: String
    let capabilityID: String
    let title: String
    let isReadOnly: Bool
    let requiresAllResources: Bool

    var supportsAsk: Bool {
        !isReadOnly && id != "eventkit_calendars_delete_calendar"
    }

    var needsMessageAttachments: Bool {
        id == "messages_get_attachment"
    }
}

extension ProviderPermissionKind {
    static let botOrder: [Self] = [
        .reminders, .calendarsAndEvents, .mail, .contacts, .messages, .notes, .mapkit, .corelocation, .vision,
    ]

    var botTools: [BotTool] {
        Self.botCatalog[self] ?? []
    }

    func presetTools(readOnly: Bool, allResources: Bool, allowSending: Bool) -> [BotTool] {
        botTools.filter { tool in
            (!readOnly || tool.isReadOnly) && (allResources || !tool.requiresAllResources)
                && (tool.capabilityID != "messages.send" || allowSending)
        }
    }

    private static let botCatalog: [Self: [BotTool]] = {
        let definitions = Dictionary(grouping: listBotTools(), by: \.capabilityId)
        let labels = Dictionary(uniqueKeysWithValues: botLabels.enumerated().map { index, label in
            (label.id, (order: index, title: label.title))
        })
        return CapabilityCatalog.shippedByProvider.mapValues { capabilities in
            var tools: [BotTool] = []
            for capability in capabilities {
                for entry in definitions[capability.capabilityID] ?? [] {
                    // A capability without a standalone operation uses its own ID as the grant name.
                    let fallback = entry.name == entry.capabilityId ? capability.label : entry.name
                    tools.append(BotTool(
                        id: entry.name,
                        capabilityID: entry.capabilityId,
                        title: labels[entry.name]?.title ?? fallback,
                        isReadOnly: capability.isReadOnly && entry.name != "mail_export_messages",
                        requiresAllResources: allResourceTools.contains(entry.name)
                            || (entry.name.hasPrefix("contacts_") && !selectedContactTools.contains(entry.name))
                    ))
                }
            }
            tools.sort { (labels[$0.id]?.order ?? .max) < (labels[$1.id]?.order ?? .max) }
            return tools
        }
    }()

    /// These act outside any selection. Notes itself chooses where a deleted note goes.
    private static let allResourceTools: Set<String> = [
        "eventkit_reminders_create_list", "eventkit_calendars_create_calendar",
        "notes_create_folder", "notes_delete_folder", "notes_delete_note",
    ]

    /// Every other Contacts tool, including a future one, requires all contacts.
    private static let selectedContactTools: Set<String> = [
        "contacts_list_contacts", "contacts_search_contacts", "contacts_get_contact",
        "contacts_update_contact", "contacts_delete_contact",
    ]

    /// Presentation order only. Rust determines which tools exist and which capability each needs.
    private static let botLabels: [(id: String, title: String)] = [
        ("eventkit_reminders_list_lists", "List lists"),
        ("eventkit_reminders_list_reminders", "List reminders"),
        ("eventkit_reminders_get_reminder", "Get a reminder"),
        ("eventkit_reminders_search_reminders", "Search reminders"),
        ("eventkit_reminders_create_reminder", "Create reminders"),
        ("eventkit_reminders_create_list", "Create lists"),
        ("eventkit_reminders_update_reminder", "Edit reminders"),
        ("eventkit_reminders_move_reminder", "Move reminders"),
        ("eventkit_reminders_complete_reminder", "Complete reminders"),
        ("eventkit_reminders_uncomplete_reminder", "Reopen reminders"),
        ("eventkit_reminders_set_reminder_alarms", "Set alarms"),
        ("eventkit_reminders_set_reminder_recurrence", "Set recurrence"),
        ("eventkit.reminders.alarms", "Alarms on create & edit"),
        ("eventkit.reminders.recurrence", "Recurrence on create & edit"),
        ("eventkit_reminders_delete_reminder", "Delete reminders"),
        ("eventkit_reminders_delete_list", "Delete lists"),
        ("eventkit_calendars_list_calendars", "List calendars"),
        ("eventkit_events_list_events", "List events"),
        ("eventkit_events_get_event", "Get an event"),
        ("eventkit_events_search_events", "Search events"),
        ("eventkit_events_create_event", "Create events"),
        ("eventkit_events_update_event", "Edit events"),
        ("eventkit_events_move_event", "Move events"),
        ("eventkit_events_delete_event", "Delete events"),
        ("eventkit_events_set_event_alarms", "Set alarms"),
        ("eventkit_events_set_event_recurrence", "Set recurrence"),
        ("eventkit.events.alarms", "Alarms on create & edit"),
        ("eventkit.events.recurrence", "Recurrence on create & edit"),
        ("eventkit_events_accept_invitation", "Accept invitations"),
        ("eventkit_events_decline_invitation", "Decline invitations"),
        ("eventkit_events_tentative_invitation", "Mark tentative"),
        ("eventkit_calendars_create_calendar", "Create calendars"),
        ("eventkit_calendars_update_calendar", "Edit calendars"),
        ("eventkit_calendars_delete_calendar", "Delete calendars"),
        ("mail_list_accounts", "List accounts"),
        ("mail_list_mailboxes", "List mailboxes"),
        ("mail_list_threads", "List threads"),
        ("mail_get_thread", "Get a thread"),
        ("mail_get_message", "Get a message"),
        ("mail_get_attachment", "Get attachments"),
        ("mail_search_messages", "Search messages"),
        ("mail_export_messages", "Export messages"),
        ("mail_create_draft", "Create drafts"),
        ("mail_delete_draft", "Delete drafts"),
        ("mail_send_draft", "Send drafts"),
        ("mail_send_message", "Send messages"),
        ("mail_update_messages", "Edit messages"),
        ("mail_move_messages", "Move messages"),
        ("mail_delete_messages", "Delete messages"),
        ("contacts_list_contacts", "List contacts"),
        ("contacts_list_groups", "List groups"),
        ("contacts_list_containers", "List accounts"),
        ("contacts_get_contact", "Get a contact"),
        ("contacts_search_contacts", "Search contacts"),
        ("contacts_create_contact", "Create contacts"),
        ("contacts_create_group", "Create groups"),
        ("contacts_update_contact", "Edit contacts"),
        ("contacts_link_contacts", "Link contacts"),
        ("contacts_unlink_contacts", "Unlink contacts"),
        ("contacts_update_group", "Edit groups"),
        ("contacts_delete_contact", "Delete contacts"),
        ("contacts_delete_group", "Delete groups"),
        ("messages_list_chats", "List chats"),
        ("messages_list_messages", "List messages"),
        ("messages_search_messages", "Search messages"),
        ("messages_get_attachment", "Get attachments"),
        ("messages_send_message", "Send messages"),
        ("notes_list_folders", "List folders"),
        ("notes_list_notes", "List notes"),
        ("notes_get_note", "Get a note"),
        ("notes_get_attachment", "Get attachments"),
        ("notes_search_notes", "Search notes"),
        ("notes_create_note", "Create notes"),
        ("notes_update_note", "Edit notes"),
        ("notes_move_note", "Move notes"),
        ("notes_delete_note", "Delete notes"),
        ("notes_create_folder", "Create folders"),
        ("notes_delete_folder", "Delete folders"),
        ("mapkit_search_places", "Search places"),
        ("mapkit_search_nearby", "Search nearby"),
        ("mapkit_get_place", "Get a place"),
        ("mapkit_forward_geocode", "Find coordinates"),
        ("mapkit_reverse_geocode", "Find an address"),
        ("mapkit_calculate_route", "Calculate routes"),
        ("mapkit_estimate_travel_time", "Estimate travel time"),
        ("mapkit_open_navigation", "Open navigation"),
        ("corelocation_get_current_location", "Get current location"),
        ("vision_recognize_text", "Recognize text"),
        ("vision_recognize_documents", "Read documents"),
        ("vision_detect_barcodes", "Detect barcodes"),
        ("vision_detect_face_landmarks", "Detect faces"),
    ]
}
