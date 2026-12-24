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
        if let phoneNumber, !contact.phoneNumbers.contains(where: {
            isSamePhone($0.value.stringValue, phoneNumber)
        }) { return false }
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

    /// One number may carry a country code or trunk zero the other leaves out.
    private static func isSamePhone(_ first: String, _ second: String) -> Bool {
        let digits = [first, second]
            .map { String($0.filter(\.isWholeNumber).drop { $0 == "0" }) }
            .sorted { $0.count < $1.count }
        return digits[0] == digits[1] ? !digits[0].isEmpty : digits[0].count >= 7 && digits[1].hasSuffix(digits[0])
    }
}
