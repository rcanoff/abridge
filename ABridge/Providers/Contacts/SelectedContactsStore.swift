@preconcurrency import Contacts
import Foundation

/// Keeps one request inside the cards selected for its agent. It reads and writes raw cards only, so a
/// linked card never contributes fields, and it never looks up accounts, groups or hidden cards.
@MainActor
struct SelectedContactsStore: ContactsStoreing {
    private let base: any ContactsStoreing
    private let identifiers: Set<String>

    init(base: any ContactsStoreing, identifiers: [String]) {
        self.base = base
        self.identifiers = Set(identifiers).subtracting([""])
    }

    func contactsAuthorizationStatus() -> CNAuthorizationStatus {
        base.contactsAuthorizationStatus()
    }

    // MARK: - Selected cards

    func fetchCards(identifiers requested: [String], keysToFetch: [CNKeyDescriptor]) throws -> [CNContact] {
        let allowed = identifiers.intersection(requested)
        // An empty selection must never become an unfiltered query.
        guard !allowed.isEmpty else { return [] }
        let cards = try hidingFrameworkErrors {
            try base.fetchCards(identifiers: allowed.sorted(), keysToFetch: keysToFetch)
        }.filter { allowed.contains($0.identifier) }
        let copies = Dictionary(grouping: cards, by: \.identifier)
        return cards.filter { copies[$0.identifier]?.count == 1 }
    }

    func saveCard(_ card: CNMutableContact, wroteNote: Bool) throws {
        try requireSelected(card.identifier)
        try hidingFrameworkErrors { try base.saveCard(card, wroteNote: wroteNote) }
    }

    func deleteCard(_ card: CNMutableContact) throws {
        try requireSelected(card.identifier)
        try hidingFrameworkErrors { try base.deleteCard(card) }
    }

    func fetchContacts(containerIdentifier: String?) throws -> [CNContact] {
        guard containerIdentifier == nil else { throw ContactsProviderError.allContactsRequired }
        return try fetchCards(identifiers: Array(identifiers), keysToFetch: ContactsKeyDescriptors.selectedList)
    }

    func fetchContact(identifier: String) throws -> CNContact? {
        try fetchCards(identifiers: [identifier], keysToFetch: ContactsKeyDescriptors.card).first
    }

    func searchContacts(
        name: String?,
        emailAddress: String?,
        phoneNumber: String?,
        containerIdentifier: String?
    ) throws -> [CNContact] {
        try fetchContacts(containerIdentifier: containerIdentifier).filter {
            ContactsSearchSupport.matches($0, name: name, emailAddress: emailAddress, phoneNumber: phoneNumber)
        }
    }

    func updateContact(identifier: String, fields: [String: Any], review: NativeActionReview?) throws -> CNContact {
        // A relation names another person, and scoped reads leave it out.
        guard !fields.keys.contains("contact_relations") else { throw ContactsProviderError.allContactsRequired }
        let (card, mutable) = try editableCard(identifier)
        try ContactsDeserialization.applyWritableFields(from: fields, to: mutable)
        try review?.inspect(card: card)
        try saveCard(mutable, wroteNote: fields.keys.contains("note"))
        guard let saved = try? fetchContact(identifier: identifier) else {
            throw ContactsProviderError.contactsError(
                "The contact was changed but could not be read back. Check it before trying again."
            )
        }
        return saved
    }

    func deleteContact(identifier: String, review: NativeActionReview?) throws {
        let (card, mutable) = try editableCard(identifier)
        try review?.inspect(card: card)
        try deleteCard(mutable)
    }

    private func editableCard(_ identifier: String) throws -> (CNContact, CNMutableContact) {
        guard let card = try fetchContact(identifier: identifier) else { throw Self.unknown(identifier) }
        guard let mutable = card.mutableCopy() as? CNMutableContact else {
            throw ContactsProviderError.contactsError("Failed to copy contact")
        }
        return (card, mutable)
    }

    private func requireSelected(_ identifier: String) throws {
        guard identifiers.contains(identifier) else { throw Self.unknown(identifier) }
    }

    private static func unknown(_ identifier: String) -> ContactsProviderError {
        .invalidArguments("Unknown contact_identifier: \(identifier)")
    }

    private func hidingFrameworkErrors<T>(_ work: () throws -> T) throws -> T {
        do {
            return try work()
        } catch ContactsProviderError.contactsError {
            throw ContactsProviderError.contactsError("Contacts could not complete the request on the server Mac.")
        }
    }

    // MARK: - Needs all contacts

    /// Only creation asks for a default account, and creation is refused below.
    func defaultContainerIdentifier() -> String {
        ""
    }

    func containerIdentifiers(forContact _: String) -> [String] {
        []
    }

    func listContainers() throws -> [ContactsContainerRecord] {
        throw ContactsProviderError.allContactsRequired
    }

    func fetchGroups(containerIdentifier _: String?) throws -> [CNGroup] {
        throw ContactsProviderError.allContactsRequired
    }

    func createContact(in _: String, contact _: CNMutableContact, review _: NativeActionReview?) throws -> CNContact {
        throw ContactsProviderError.allContactsRequired
    }

    func createGroup(in _: String, name _: String, review _: NativeActionReview?) throws -> CNGroup {
        throw ContactsProviderError.allContactsRequired
    }

    func updateGroup(identifier _: String, fields _: [String: Any], review _: NativeActionReview?) throws -> CNGroup {
        throw ContactsProviderError.allContactsRequired
    }

    func linkContacts(fromIdentifier _: String, toIdentifier _: String,
                      review _: NativeActionReview?) throws -> CNContact
    {
        throw ContactsProviderError.allContactsRequired
    }

    func unlinkContact(identifier _: String, review _: NativeActionReview?) throws -> CNContact {
        throw ContactsProviderError.allContactsRequired
    }

    func deleteGroup(identifier _: String, review _: NativeActionReview?) throws {
        throw ContactsProviderError.allContactsRequired
    }
}
