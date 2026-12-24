@preconcurrency import Contacts
import Foundation

extension LiveContactsStore {
    /// The raw cards an agent can be given in Settings. Uses current macOS access and never asks for it.
    nonisolated static func settingsContacts() throws -> [BotResource] {
        let status = ContactsPermissionStatusMapper.map(CNContactStore.authorizationStatus(for: .contacts))
        guard status.grantsReadAccess else { throw ContactsProviderError.permissionDenied }
        let store = CNContactStore()
        let request = rawCardRequest(keysToFetch: [
            CNContactFormatter.descriptorForRequiredKeys(for: .fullName),
            CNContactOrganizationNameKey as CNKeyDescriptor,
        ])
        do {
            var cards: [BotResource] = []
            try store.enumerateContacts(with: request) { card, _ in
                cards.append(BotResource(id: card.identifier, title: settingsTitle(of: card)))
            }
            return try settingsChoices(
                cards,
                handles: { try settingsHandles(for: $0, in: store) },
                account: { identifier in
                    let predicate = CNContainer.predicateForContainerOfContact(withIdentifier: identifier)
                    return try store.containers(matching: predicate).first?.name
                }
            )
        } catch {
            throw ContactsProviderError.contactsError("Contacts could not be read on the server Mac.")
        }
    }

    /// `handles` runs once, for the cards that share a title. `account` is a query for each card, so it runs only
    /// for cards that also share every handle. Cards that are still the same are numbered.
    nonisolated static func settingsChoices(
        _ cards: [BotResource],
        handles: ([String]) throws -> [String: [String]],
        account: (String) throws -> String?
    ) throws -> [BotResource] {
        // An identifier that names two cards can’t identify either.
        let usable = Dictionary(grouping: cards, by: \.id).values.filter { copies in
            copies.count == 1 && !copies[0].id.allSatisfy(\.isWhitespace)
        }.flatMap(\.self)
        let groups = Dictionary(grouping: usable, by: \.title).values
        let repeated = groups.filter { $0.count > 1 }.flatMap(\.self)
        let found = repeated.isEmpty ? [:] : try handles(repeated.map(\.id))
        let described = try groups.flatMap { group in
            try group.count > 1 ? describe(group, handles: found, account: account) : group
        }
        return Dictionary(grouping: described, by: \.title).values.flatMap { group in
            guard group.count > 1 else { return group }
            return group.sorted { $0.id < $1.id }.enumerated().map { index, card in
                BotResource(id: card.id, title: "\(card.title) #\(index + 1)")
            }
        }.sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
    }

    nonisolated static func rawCardRequest(keysToFetch: [CNKeyDescriptor]) -> CNContactFetchRequest {
        let request = CNContactFetchRequest(keysToFetch: keysToFetch)
        request.unifyResults = false
        return request
    }

    private nonisolated static func settingsTitle(of card: CNContact) -> String {
        let name = CNContactFormatter.string(from: card, style: .fullName) ?? ""
        let organization = card.organizationName
        if name.isEmpty { return organization.isEmpty ? "No name" : organization }
        return organization.isEmpty || organization == name ? name : "\(name) (\(organization))"
    }

    /// Adds the first handle and, when another card has it too, one that only this card has. Cards that still
    /// match show every handle. A card only ever shows its own handles, as they are written on it.
    private nonisolated static func describe(
        _ group: [BotResource],
        handles: [String: [String]],
        account: (String) throws -> String?
    ) throws -> [BotResource] {
        func keys(_ card: BotResource) -> Set<String> {
            Set(handles[card.id, default: []].map(handleKey))
        }
        let uses = Dictionary(group.flatMap(keys).map { ($0, 1) }, uniquingKeysWith: +)
        func compact(_ card: BotResource) -> [String] {
            let all = handles[card.id, default: []]
            guard let first = all.first else { return [] }
            guard let own = all.first(where: { uses[handleKey($0)] == 1 }), own != first else { return [first] }
            return [first, own]
        }
        let sameLabel = Dictionary(grouping: group) { compact($0).map(handleKey) }
        let sameHandles = Dictionary(grouping: group, by: keys)
        return try group.map { card in
            let short = compact(card)
            var parts = sameLabel[short.map(handleKey)]?.count == 1 ? short : handles[card.id, default: []]
            if let twins = sameHandles[keys(card)], twins.count > 1,
               let name = try account(card.id), !name.isEmpty
            {
                parts.insert(name, at: 0)
            }
            return parts.isEmpty ? card : BotResource(
                id: card.id, title: "\(card.title) – \(parts.joined(separator: ", "))"
            )
        }
    }

    /// Ignores letter case and phone punctuation. Keeps a leading plus, extensions and dialing controls, because
    /// they change which number is called.
    private nonisolated static func handleKey(_ handle: String) -> String {
        let lowercased = handle.lowercased()
        return lowercased.contains("@") ? lowercased : lowercased.filter { !$0.isWhitespace && !"()-.".contains($0) }
    }

    nonisolated static func settingsHandles(of card: CNContact) -> [String] {
        (card.emailAddresses.map { $0.value as String } + card.phoneNumbers.map(\.value.stringValue))
            .filter { !$0.isEmpty }
    }

    private nonisolated static func settingsHandles(
        for identifiers: [String],
        in store: CNContactStore
    ) throws -> [String: [String]] {
        let request = rawCardRequest(keysToFetch: [
            CNContactEmailAddressesKey as CNKeyDescriptor,
            CNContactPhoneNumbersKey as CNKeyDescriptor,
        ])
        request.predicate = CNContact.predicateForContacts(withIdentifiers: identifiers)
        var handles: [String: [String]] = [:]
        try store.enumerateContacts(with: request) { card, _ in
            handles[card.identifier] = settingsHandles(of: card)
        }
        return handles
    }
}
