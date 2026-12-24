@preconcurrency import Contacts
import CryptoKit
@preconcurrency import EventKit
import Foundation

/// One private gate per invocation. Both passes run the scoped handler with the same arguments.
/// The first stops at the actual mutation, the second compares the freshly resolved objects there.
@MainActor
final class NativeActionReview {
    private enum Stop: Error { case review, changed }

    private let arguments: [String: Any]
    private let run: @MainActor (NativeActionReview) -> ProviderResponse
    private var claim: (@MainActor () -> Bool)?
    private var claimed = false
    private var prepared = false
    private var finished = false
    private var snapshot: Data?
    private(set) var eventDestination: EKCalendar?
    private(set) var previewJSON: String?

    init(payload: String, run: @escaping @MainActor (NativeActionReview) -> ProviderResponse) throws {
        guard let fields = try JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any] else {
            throw Stop.changed
        }
        arguments = fields
        self.run = run
    }

    /// A normal validation error is returned without opening a window. No preview means no grant.
    func prepare() -> ProviderResponse? {
        guard !prepared else { return Self.unavailable }
        prepared = true
        let response = run(self)
        guard !response.ok else { return Self.unavailable }
        return previewJSON == nil ? response : nil
    }

    func execute(ifAuthorized authorize: @escaping @MainActor () -> Bool) -> ProviderResponse? {
        guard prepared, snapshot != nil, !finished else { return nil }
        finished = true
        claim = authorize
        defer { claim = nil }
        let response = run(self)
        return claimed ? response : nil
    }

    private static let unavailable = ProviderResponse(
        ok: false, payloadJson: "{}",
        errorJson: #"{"code":"approval_denied","message":"This operation could not be reviewed on the server Mac."}"#
    )

    func inspect(_ target: [String: Any], imageDigests: [[String: String]] = []) throws {
        let identity: [String: Any] = ["target": target, "images": imageDigests]
        let current = try JSONSerialization.data(withJSONObject: identity, options: [.sortedKeys])
        if !finished {
            let data = try JSONSerialization.data(withJSONObject: ["target": target, "request": arguments],
                                                  options: [.sortedKeys, .withoutEscapingSlashes])
            snapshot = current
            previewJSON = String(bytes: data, encoding: .utf8)
            throw Stop.review
        }
        guard !claimed, current == snapshot, claim?() == true else { throw Stop.changed }
        claimed = true
    }
}

extension NativeActionReview {
    func inspect(container identifier: String, in store: any ContactsStoreing) throws {
        guard let container = try store.listContainers().first(where: { $0.identifier == identifier }) else {
            throw Stop.changed
        }
        try inspect(["account": container.name, "identifier": identifier, "type": container.type])
    }

    func inspect(contacts: [CNContact], in store: any ContactsStoreing) throws {
        var digests = [[String: String]]()
        let records = try contacts.map { contact -> [String: Any] in
            let containers = store.containerIdentifiers(forContact: contact.identifier).sorted()
            guard !containers.isEmpty
            else { throw ContactsProviderError.invalidArguments("Contact account unavailable") }
            digests.append(imageDigests(of: contact))
            return ["contact": visibleFields(of: contact), "containers": containers]
        }
        try inspect(["contacts": records], imageDigests: digests)
    }

    /// A raw card of an agent limited to selected contacts: no account lookup and no relations.
    func inspect(card: CNContact) throws {
        try inspect(["contacts": [["contact": visibleFields(of: card, includingRelations: false)]]],
                    imageDigests: [imageDigests(of: card)])
    }

    /// Only the local projection is redacted. Keep comparison-only data out of the preview.
    private func visibleFields(of contact: CNContact, includingRelations: Bool = true) -> [String: Any] {
        ContactsSerialization.contactJSONObject(from: contact, includingRelations: includingRelations)
            .filter { $0.key != "image_data" && $0.key != "thumbnail_image_data" }
    }

    private func imageDigests(of contact: CNContact) -> [String: String] {
        ["photo": contact.imageData, "thumbnail": contact.thumbnailImageData]
            .compactMapValues { $0.map { Data(SHA256.hash(data: $0)).base64EncodedString() } }
    }

    func inspect(reminder: EKReminder, destination: EKCalendar? = nil) throws {
        var target: [String: Any] = ["reminder": EventKitSerialization.reminderJSONObject(from: reminder)]
        if let destination { target["destination"] = EventKitSerialization.calendarJSONObject(from: destination) }
        try inspect(target)
    }

    func inspect(calendar: EKCalendar, source: EKSource? = nil) throws {
        var target: [String: Any] = ["calendar": EventKitSerialization.calendarJSONObject(from: calendar)]
        if let source { target["new_source"] = EventKitSerialization.sourceJSONObject(from: source) }
        try inspect(target)
    }

    func inspectListDeletion(_ calendar: EKCalendar, store: any EventKitStoreing) throws {
        guard !calendar.allowedEntityTypes.contains(.event) else { throw Stop.changed }
        var target: [String: Any] = ["calendar": EventKitSerialization.calendarJSONObject(from: calendar)]
        let predicate = store.predicateForReminders(in: [calendar])
        let records = try store.fetchReminders(matching: predicate)
            .sorted { $0.calendarItemIdentifier < $1.calendarItemIdentifier }
        target["delete_all_reminders"] = records.map(EventKitSerialization.reminderJSONObject)
        try inspect(target)
    }

    func inspect(event: EKEvent, span: EKSpan, provider: EventKitProvider, moving: Bool) throws {
        guard span == .thisEvent else {
            throw EventKitProviderError.invalidArguments(
                "Ask on the server Mac can only review one occurrence. Use span this_event. Nothing was changed."
            )
        }
        var target: [String: Any] = [
            "event": provider.serializedEventJSONObject(from: event),
            "span": "this occurrence",
        ]
        var destination: EKCalendar?
        if moving, let identifier = SchemaTrustedPayload.optionalString(arguments, "calendar_identifier") {
            guard let calendar = provider.store.eventCalendars().first(where: { $0.calendarIdentifier == identifier })
            else {
                throw EventKitProviderError.invalidArguments("Unknown calendar_identifier: \(identifier)")
            }
            target["destination"] = EventKitSerialization.calendarJSONObject(from: calendar)
            destination = calendar
        }
        try inspect(target)
        // Set only on the executing pass. Do not fetch a different object after the claim.
        eventDestination = destination
    }
}

extension NativeActionReview {
    /// A future operation is not reviewable until its mutation boundary is explicitly wired.
    static func supports(_ request: ProviderRequest, tool: String) -> Bool {
        let operation = request.operation
        switch request.provider {
        case "contacts":
            let supported = ["create_contact", "create_group", "delete_contact", "delete_group",
                             "update_contact", "update_group", "link_contacts", "unlink_contacts"]
            return tool == "contacts_" + operation && supported.contains(operation)
        case "eventkit":
            let category: String
            switch operation {
            case "create_reminder", "update_reminder", "move_reminder", "delete_reminder", "create_list", "delete_list",
                 "complete_reminder", "uncomplete_reminder", "set_reminder_alarms", "set_reminder_recurrence":
                category = "reminders"
            case "create_calendar", "update_calendar": category = "calendars"
            case "create_event", "update_event", "move_event", "delete_event", "set_event_alarms",
                 "set_event_recurrence",
                 "accept_invitation", "decline_invitation", "tentative_invitation": category = "events"
            default: return false
            }
            return tool == "eventkit_\(category)_\(operation)"
        default: return false
        }
    }
}
