@preconcurrency import Contacts
import Foundation

enum ContactsSearchSupport {
    static func intersectContacts(_ contactSets: [[CNContact]]) -> [CNContact] {
        guard let firstSet = contactSets.first else {
            return []
        }

        if contactSets.count == 1 {
            return firstSet
        }

        var commonIdentifiers = Set(firstSet.map(\.identifier))
        for contactSet in contactSets.dropFirst() {
            commonIdentifiers.formIntersection(Set(contactSet.map(\.identifier)))
        }

        return firstSet.filter { commonIdentifiers.contains($0.identifier) }
    }

    /// Search inside already permitted cards. An Apple predicate would query every contact.
    static func matches(_ contact: CNContact, name: String?, emailAddress: String?, phoneNumber: String?) -> Bool {
        if let name, !matchesName(contact, name) { return false }
        if let emailAddress, !contact.emailAddresses.contains(where: {
            ($0.value as String).caseInsensitiveCompare(emailAddress) == .orderedSame
        }) { return false }
        if let phoneNumber, !hasPhone(contact, phoneNumber) { return false }
        return true
    }

    private static func matchesName(_ contact: CNContact, _ name: String) -> Bool {
        let words = [
            contact.givenName, contact.middleName, contact.familyName, contact.nickname, contact.organizationName,
        ].flatMap { $0.split(whereSeparator: \.isWhitespace) }
        let terms = name.split(whereSeparator: \.isWhitespace)
        return !terms.isEmpty && terms.allSatisfy { term in
            words.contains {
                $0.range(of: term, options: [.anchored, .caseInsensitive, .diacriticInsensitive]) != nil
            }
        }
    }

    /// Exact apart from punctuation: a country code, leading zero, extension or dialing control can name another line.
    private static func hasPhone(_ contact: CNContact, _ phoneNumber: String) -> Bool {
        let key = contactHandleKey(handle: phoneNumber)
        guard key.rangeOfCharacter(from: .decimalDigits) != nil else { return false }
        return contact.phoneNumbers.contains { contactHandleKey(handle: $0.value.stringValue) == key }
    }
}
