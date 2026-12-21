@testable import ABridge
import Contacts
import Foundation
import Testing

@Suite("ContactsProviderListContacts")
struct ContactsProviderListContactsTests {
    @Test
    @MainActor
    func listContainersMarksOnlyTheDefault() throws {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .authorized
        mockStore.knownContainerIdentifiers = ["container-1", "icloud"]
        mockStore.defaultContainerIdentifierValue = "icloud"
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(operation: "list_containers", payloadJson: "{}")

        #expect(response.ok == true)
        let data = try #require(response.payloadJson.data(using: .utf8))
        let containers = try #require(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        let defaultContainer = containers.first { $0["identifier"] as? String == "icloud" }
        #expect(defaultContainer?["is_default"] as? Bool == true)
        #expect(defaultContainer?["type"] as? String == "local")
        #expect(defaultContainer?["name"] as? String == "icloud")
        let other = containers.first { $0["identifier"] as? String == "container-1" }
        #expect(other?["is_default"] == nil)
    }

    @Test
    @MainActor
    func listContactsReturnsPermissionDeniedWhenUnauthorized() {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .denied
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(operation: "list_contacts", payloadJson: "{}")

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("permission_denied") == true)
    }

    @Test
    @MainActor
    func listContactsSucceedsWithLimitedAuthorization() throws {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = try #require(CNAuthorizationStatus(rawValue: 4))
        mockStore.contacts = [ContactsTestSupport.makeRichContact()]
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(operation: "list_contacts", payloadJson: "{}")

        #expect(response.ok == true)
        #expect(response.payloadJson.contains("given_name"))
        #expect(response.payloadJson.contains("Jane"))
    }

    @Test
    @MainActor
    func contactFetchRequestsPhotoBytesOnlyForDetail() {
        let list = Set(ContactsKeyDescriptors.list.compactMap { $0 as? String })
        let detail = Set(ContactsKeyDescriptors.detail.compactMap { $0 as? String })
        let photos = [CNContactImageDataKey, CNContactThumbnailImageDataKey]
        #expect(list.isDisjoint(with: photos))
        #expect(detail.isSuperset(of: photos))
        #expect(list.contains(CNContactImageDataAvailableKey))
        #expect(list.contains(CNContactNoteKey))
        #expect(list.contains(CNContactPostalAddressesKey) == false)
    }

    @Test
    @MainActor
    func listKeepsAllLookupValuesWithoutDetailOrPhotos() throws {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .authorized
        let contact = try #require(ContactsTestSupport.makeRichContact().mutableCopy() as? CNMutableContact)
        contact.imageData = Data([1, 2, 3])
        contact.phoneNumbers.append(CNLabeledValue(label: nil, value: CNPhoneNumber(stringValue: "+1-555-0101")))
        contact.emailAddresses.append(CNLabeledValue(label: nil, value: "janey@example.com" as NSString))
        mockStore.contacts = [contact]
        mockStore.contactContainers[contact.identifier] = "icloud"
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(operation: "list_contacts", payloadJson: "{}")

        #expect(response.ok == true)
        let data = try #require(response.payloadJson.data(using: .utf8))
        let decoded = try JSONSerialization.jsonObject(with: data) as? [[String: Any]]
        let contacts = try #require(decoded)
        #expect(contacts.count == 1)
        let row = try #require(contacts.first)
        #expect(row["identifier"] as? String == contact.identifier)
        #expect(row["container_identifier"] as? String == "icloud")
        #expect(row["given_name"] as? String == "Jane")
        #expect(row["nickname"] as? String == "Janey")
        #expect(row["job_title"] as? String == "Engineer")
        #expect(row["image_data_available"] as? Bool == true)
        #expect(row["image_data"] == nil)
        #expect(row["thumbnail_image_data"] == nil)
        #expect(row["postal_addresses"] == nil)
        #expect(row["birthday"] == nil)
        let phones = try #require(row["phone_numbers"] as? [[String: Any]])
        let numbers = phones.compactMap { ($0["value"] as? [String: String])?["string_value"] }
        #expect(numbers == ["+1-555-0100", "+1-555-0101"])
        let emails = try #require(row["email_addresses"] as? [[String: Any]])
        #expect(emails.compactMap { $0["value"] as? String } == ["jane@example.com", "janey@example.com"])
    }

    @Test
    @MainActor
    func listContactsPassesContainerIdentifierToStore() {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .authorized
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(
            operation: "list_contacts",
            payloadJson: #"{"container_identifier":"container-1"}"#
        )

        #expect(response.ok == true)
    }

    @Test
    @MainActor
    func listContactsRejectsUnknownContainerIdentifier() {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .authorized
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(
            operation: "list_contacts",
            payloadJson: #"{"container_identifier":"missing"}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
    }

    @Test
    @MainActor
    func listContactsRejectsInvalidContainerIdentifierType() {
        let mockStore = MockContactsStore()
        mockStore.authorizationStatus = .authorized
        let provider = ContactsProvider(store: mockStore)

        let response = provider.handle(
            operation: "list_contacts",
            payloadJson: #"{"container_identifier":123}"#
        )

        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
    }
}
