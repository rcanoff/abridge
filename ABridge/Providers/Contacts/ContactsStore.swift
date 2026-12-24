@preconcurrency import Contacts
import Foundation

@MainActor
enum ContactsKeyDescriptors {
    /// Rust also uses list_contacts for fuzzy ranking and Messages handle lookup.
    static let list: [CNKeyDescriptor] = [
        CNContactIdentifierKey as CNKeyDescriptor,
        CNContactGivenNameKey as CNKeyDescriptor,
        CNContactFamilyNameKey as CNKeyDescriptor,
        CNContactMiddleNameKey as CNKeyDescriptor,
        CNContactNamePrefixKey as CNKeyDescriptor,
        CNContactNameSuffixKey as CNKeyDescriptor,
        CNContactNicknameKey as CNKeyDescriptor,
        CNContactOrganizationNameKey as CNKeyDescriptor,
        CNContactJobTitleKey as CNKeyDescriptor,
        CNContactNoteKey as CNKeyDescriptor,
        CNContactImageDataAvailableKey as CNKeyDescriptor,
        CNContactPhoneNumbersKey as CNKeyDescriptor,
        CNContactEmailAddressesKey as CNKeyDescriptor,
    ]

    /// Selected cards in list and search. Relations name other people, so they are not even fetched, and
    /// photo bytes are left to `card`.
    static let selectedList: [CNKeyDescriptor] = list + [
        CNContactTypeKey as CNKeyDescriptor,
        CNContactDepartmentNameKey as CNKeyDescriptor,
        CNContactPhoneticGivenNameKey as CNKeyDescriptor,
        CNContactPhoneticMiddleNameKey as CNKeyDescriptor,
        CNContactPhoneticFamilyNameKey as CNKeyDescriptor,
        CNContactPhoneticOrganizationNameKey as CNKeyDescriptor,
        CNContactPreviousFamilyNameKey as CNKeyDescriptor,
        CNContactBirthdayKey as CNKeyDescriptor,
        CNContactNonGregorianBirthdayKey as CNKeyDescriptor,
        CNContactPostalAddressesKey as CNKeyDescriptor,
        CNContactUrlAddressesKey as CNKeyDescriptor,
        CNContactDatesKey as CNKeyDescriptor,
        CNContactInstantMessageAddressesKey as CNKeyDescriptor,
        CNContactSocialProfilesKey as CNKeyDescriptor,
    ]

    /// One selected card.
    static let card: [CNKeyDescriptor] = selectedList + [
        CNContactImageDataKey as CNKeyDescriptor,
        CNContactThumbnailImageDataKey as CNKeyDescriptor,
    ]

    static let detail: [CNKeyDescriptor] = card + [CNContactRelationsKey as CNKeyDescriptor]
}

struct ContactsContainerRecord: Equatable {
    var identifier: String
    var name: String
    var type: String
    var isDefault: Bool
}

@MainActor
protocol ContactsStoreing {
    func contactsAuthorizationStatus() -> CNAuthorizationStatus
    func defaultContainerIdentifier() -> String
    func listContainers() throws -> [ContactsContainerRecord]
    func containerIdentifiers(forContact identifier: String) -> [String]
    func fetchContacts(containerIdentifier: String?) throws -> [CNContact]
    func fetchGroups(containerIdentifier: String?) throws -> [CNGroup]
    func fetchContact(identifier: String) throws -> CNContact?
    func searchContacts(
        name: String?,
        emailAddress: String?,
        phoneNumber: String?,
        containerIdentifier: String?
    ) throws -> [CNContact]
    func createContact(in containerIdentifier: String, contact: CNMutableContact, review: NativeActionReview?) throws
        -> CNContact
    func createGroup(in containerIdentifier: String, name: String, review: NativeActionReview?) throws -> CNGroup
    func updateGroup(identifier: String, fields: [String: Any], review: NativeActionReview?) throws -> CNGroup
    func updateContact(identifier: String, fields: [String: Any], review: NativeActionReview?) throws -> CNContact
    func deleteContact(identifier: String, review: NativeActionReview?) throws
    func linkContacts(fromIdentifier: String, toIdentifier: String, review: NativeActionReview?) throws -> CNContact
    func unlinkContact(identifier: String, review: NativeActionReview?) throws -> CNContact
    func deleteGroup(identifier: String, review: NativeActionReview?) throws

    /// Raw cards, never unified with the cards linked to them. An unknown identifier is left out.
    func fetchCards(identifiers: [String], keysToFetch: [CNKeyDescriptor]) throws -> [CNContact]
    func saveCard(_ card: CNMutableContact, wroteNote: Bool) throws
    func deleteCard(_ card: CNMutableContact) throws
}
