import Foundation

struct CapabilityDefinition: Identifiable, Equatable {
    let id: String
    let capabilityID: String
    let label: String
    let shipped: Bool

    init(id: String, capabilityID: String, label: String, shipped: Bool) {
        self.id = id
        self.capabilityID = capabilityID
        self.label = label
        self.shipped = shipped
    }

    /// Map from the Rust-owned UniFFI catalog entry (single source of truth).
    init(_ entry: SettingsCapabilityDefinition) {
        id = entry.id
        capabilityID = entry.capabilityId
        label = entry.label
        shipped = entry.shipped
    }

    var isReadOnly: Bool {
        CapabilityCatalog.readOnlyCapabilityIDs.contains(capabilityID)
    }
}

/// Settings capability groups. IDs and labels come from Rust `list_settings_capabilities()`.
enum CapabilityCatalog {
    private static let all: [SettingsCapabilityDefinition] = listSettingsCapabilities()

    /// New capabilities require explicit selection until reviewed for this preset.
    static let defaultCapabilityIDs: Set<String> = [
        "eventkit.reminders.read", "eventkit.reminders.search",
        "eventkit.calendars.read", "eventkit.events.read", "eventkit.events.search",
        "contacts.read", "contacts.search", "notes.read", "notes.search",
        "messages.read", "messages.search", "mail.read", "mail.search",
        "mapkit.search", "mapkit.geocode", "mapkit.routing", "mapkit.read",
        "corelocation.read", "vision.barcodes",
    ]

    /// Analysis is read-only, but OCR, document and face analysis still require explicit selection.
    static let readOnlyCapabilityIDs = defaultCapabilityIDs.union(["vision.text", "vision.document", "vision.faces"])

    private static func definitions(in group: String) -> [CapabilityDefinition] {
        all.filter { $0.group == group }.map(CapabilityDefinition.init)
    }

    static let remindersCapabilities = definitions(in: "reminders")
    static let calendarsCapabilities = definitions(in: "calendars")
    static let eventsCapabilities = definitions(in: "events")
    static let contactsCapabilities = definitions(in: "contacts")
    static let notesCapabilities = definitions(in: "notes")
    static let messagesCapabilities = definitions(in: "messages")
    static let mapkitCapabilities = definitions(in: "mapkit")
    static let corelocationCapabilities = definitions(in: "corelocation")
    static let visionCapabilities = definitions(in: "vision")
    static let mailCapabilities = definitions(in: "mail")

    static let shippedByProvider: [ProviderPermissionKind: [CapabilityDefinition]] = [
        .reminders: remindersCapabilities,
        .calendarsAndEvents: calendarsCapabilities + eventsCapabilities,
        .contacts: contactsCapabilities,
        .notes: notesCapabilities,
        .messages: messagesCapabilities,
        .mapkit: mapkitCapabilities,
        .corelocation: corelocationCapabilities,
        .vision: visionCapabilities,
        .mail: mailCapabilities,
    ].mapValues { $0.filter(\.shipped) }
}
