@testable import ABridge
import Contacts
import Foundation
import Testing

/// `contacts` holds the unified person, `cards` the raw cards behind it. Every unrestricted read of the
/// mock fails, so a passing scoped call proves it never left the selected cards.
@MainActor
struct ContactScopeTests {
    private let store = MockContactsStore()
    private let bridge: AppleProviderBridge
    private let home = CNMutableContact()
    private let work = CNMutableContact()

    init() {
        for (card, email) in [(home, "riley@home.example"), (work, "riley@work.example")] {
            card.givenName = "Riley"
            card.familyName = "Park"
            card.emailAddresses = [CNLabeledValue(label: nil, value: email as NSString)]
            card.phoneNumbers = [CNLabeledValue(label: nil, value: CNPhoneNumber(stringValue: "+1 (415) 555-0100"))]
            card.contactRelations = [CNLabeledValue(label: "Hidden", value: CNContactRelation(name: "Jordan Hidden"))]
            store.contactContainers[card.identifier] = "container-1"
        }
        store.contacts = [home, work]
        store.cards = [home, work]
        store.fetchError = .contactsError("unrestricted read")
        bridge = AppleProviderBridge(contactsProvider: ContactsProvider(store: store))
    }

    private func call(_ operation: String, _ fields: [String: Any] = [:], ids: [String]?) throws -> ProviderResponse {
        try bridge.callProvider(request: request(operation, fields, ids: ids))
    }

    private func request(_ operation: String, _ fields: [String: Any], ids: [String]?) throws -> ProviderRequest {
        try ProviderRequest(provider: "contacts", operation: operation,
                            payloadJson: ContactsSerialization.jsonString(from: fields), contactIds: ids)
    }

    private func identifiers(_ response: ProviderResponse) throws -> [String] {
        try #require(response.ok, "\(response.errorJson ?? "")")
        let json = try JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8))
        return try #require(json as? [[String: Any]]).compactMap { $0["identifier"] as? String }
    }

    private func review(_ operation: String, _ fields: [String: Any], ids: [String]) throws -> NativeActionReview {
        let request = try request(operation, fields, ids: ids)
        let provider = ContactsProvider(store: store)
        return try NativeActionReview(payload: request.payloadJson) { gate in
            provider.scoped(for: request, review: gate).handle(operation: operation, payloadJson: request.payloadJson)
        }
    }

    @Test func eachRequestSeesOnlyItsOwnCardsWhateverThePayloadSays() throws {
        let forged: [String: Any] = ["contact_ids": [home.identifier], "name": "riley"]
        #expect(try identifiers(call("list_contacts", forged, ids: [work.identifier])) == [work.identifier])
        #expect(try identifiers(call("search_contacts", forged, ids: [work.identifier])) == [work.identifier])
        #expect(try identifiers(call("list_contacts", ids: [home.identifier])) == [home.identifier])
        store.fetchError = nil
        #expect(try identifiers(call("list_contacts", ids: nil)) == [home.identifier, work.identifier])
    }

    @Test func aLinkedCardReturnedByTheFrameworkIsDropped() throws {
        store.ignoresCardPredicate = true
        #expect(try identifiers(call("list_contacts", ids: [home.identifier])) == [home.identifier])
        let card = try call("get_contact", ["contact_identifier": home.identifier], ids: [home.identifier])
        #expect(card.payloadJson.contains("riley@home.example"))
        #expect(card.payloadJson.contains("riley@work.example") == false)
    }

    @Test func anIdentifierThatMatchesTwoCardsIsNotUsable() throws {
        store.cards = [home, home, work]
        #expect(try identifiers(call("list_contacts", ids: [home.identifier, work.identifier])) == [work.identifier])
        let response = try call("delete_contact", ["contact_identifier": home.identifier], ids: [home.identifier])
        #expect(response.ok == false)
        #expect(store.cards.count == 3)
    }

    @Test(arguments: [[String](), [""]])
    func anEmptySelectionNeverReachesTheFramework(ids: [String]) throws {
        #expect(try identifiers(call("list_contacts", ids: ids)).isEmpty)
        #expect(try identifiers(call("search_contacts", ["name": "Riley"], ids: ids)).isEmpty)
        for identifier in ["", home.identifier] {
            #expect(try call("get_contact", ["contact_identifier": identifier], ids: ids).ok == false)
        }
        #expect(store.cardFetches.isEmpty)
    }

    @Test(arguments: ["get_contact", "update_contact", "delete_contact"])
    func aHiddenCardAnswersLikeAMissingOne(operation: String) throws {
        let hidden = try call(operation, ["contact_identifier": home.identifier, "given_name": "X"],
                              ids: [work.identifier])
        #expect(store.cardFetches.isEmpty)
        store.cards = [work]
        let stale = try call(operation, ["contact_identifier": home.identifier, "given_name": "X"],
                             ids: [home.identifier])
        #expect(hidden.ok == false)
        #expect(hidden.errorJson?.contains("Unknown contact_identifier") == true)
        #expect(hidden.errorJson.map(errorFields) == stale.errorJson.map(errorFields))
        #expect(home.givenName == "Riley")
    }

    private func errorFields(_ json: String) -> [String: String]? {
        try? JSONDecoder().decode([String: String].self, from: Data(json.utf8))
    }

    @Test func outputLeavesOutRelationsAndTheAccount() throws {
        let selected = [home.identifier]
        for operation in ["get_contact", "update_contact"] {
            let response = try call(operation, ["contact_identifier": home.identifier], ids: selected)
            #expect(response.ok)
            let card = try JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8)) as? [String: Any]
            #expect(card?["contact_relations"] is NSNull)
            #expect(card?["container_identifier"] is NSNull)
            #expect(response.payloadJson.contains("Hidden") == false)
            #expect(response.payloadJson.contains("container-1") == false)
        }
        #expect(try call("list_contacts", ids: selected).payloadJson.contains("container-1") == false)
        store.fetchError = nil
        let full = try call("get_contact", ["contact_identifier": home.identifier], ids: nil)
        #expect(full.payloadJson.contains(#""contact_relations":[{"#))
        #expect(full.payloadJson.contains("Jordan Hidden"))
        #expect(full.payloadJson.contains("container-1"))
    }

    @Test func updateAndDeleteChangeOnlyTheRawCard() throws {
        let fields: [String: Any] = ["contact_identifier": home.identifier, "given_name": "Morgan"]
        let updated = try call("update_contact", fields, ids: [home.identifier])
        #expect(updated.ok)
        #expect(updated.payloadJson.contains("Morgan"))
        #expect(store.cards.map(\.givenName) == ["Morgan", "Riley"])
        // The unified records stay as they were: nothing was written through them.
        #expect(store.contacts.map(\.givenName) == ["Riley", "Riley"])
        #expect(store.cards.first?.contactRelations.count == 1)
        #expect(try call("delete_contact", ["contact_identifier": home.identifier], ids: [home.identifier]).ok)
        #expect(store.cards.map(\.identifier) == [work.identifier])
    }

    @Test func relationsCannotBeWritten() throws {
        let relations: [[String: Any]] = [["value": ["name": "Casey"]]]
        let response = try call("update_contact", ["contact_identifier": home.identifier,
                                                   "contact_relations": relations], ids: [home.identifier])
        #expect(response.errorJson?.contains("access to all contacts") == true)
        #expect(store.cardFetches.isEmpty)
    }

    @Test(arguments: ["container-1", "missing"])
    func containerFiltersAreRefusedWithoutALookup(container: String) throws {
        for operation in ["list_contacts", "search_contacts"] {
            let response = try call(operation, ["container_identifier": container, "name": "Riley"],
                                    ids: [home.identifier])
            #expect(response.errorJson?.contains("access to all contacts") == true)
        }
        #expect(store.cardFetches.isEmpty)
    }

    @Test(arguments: ["list_containers", "list_groups", "create_contact", "create_group", "update_group",
                      "delete_group", "link_contacts", "unlink_contacts"])
    func accountGroupAndLinkActionsNeedAllContacts(operation: String) throws {
        let fields: [String: Any] = switch operation {
        case "create_contact": ["given_name": "New"]
        case "create_group": ["name": "New"]
        case "update_group": ["group_identifier": "group", "name": "New"]
        case "delete_group": ["group_identifier": "group"]
        case "link_contacts": ["from_contact_identifier": home.identifier, "to_contact_identifier": work.identifier]
        case "unlink_contacts": ["contact_identifier": home.identifier]
        default: [:]
        }
        let selected = [home.identifier, work.identifier]
        let response = try call(operation, fields, ids: selected)
        #expect(response.ok == false)
        #expect(response.errorJson?.contains("access to all contacts") == true)
        if operation.hasPrefix("list_") == false {
            let action = try review(operation, fields, ids: selected)
            #expect(action.prepare()?.ok == false)
            #expect(action.previewJSON == nil)
        }
        #expect(store.cardFetches.isEmpty)
    }

    @Test func frameworkErrorTextIsNotReturned() throws {
        store.cardError = .contactsError("Riley Park could not be read")
        for operation in ["list_contacts", "get_contact", "update_contact", "delete_contact"] {
            let response = try call(operation, ["contact_identifier": home.identifier], ids: [home.identifier])
            #expect(response.errorJson?.contains("contacts_error") == true)
            #expect(response.errorJson?.contains("Riley") == false)
        }
    }

    @Test func revokedMacAccessStopsBeforeAnyCardIsRead() throws {
        store.authorizationStatus = .denied
        for operation in ["list_contacts", "get_contact", "update_contact", "delete_contact"] {
            let response = try call(operation, ["contact_identifier": home.identifier], ids: [home.identifier])
            #expect(response.errorJson?.contains("permission_denied") == true)
        }
        #expect(store.cardFetches.isEmpty)
    }

    @Test(arguments: zip(
        [["name": "par ril"], ["email_address": "RILEY@HOME.EXAMPLE"], ["phone_number": "+1 415-555-0100"],
         ["phone_number": "+1.415.555.0100"], ["phone_number": "+14155550100"], ["phone_number": "415-555-0100"],
         ["name": "Morgan"], ["email_address": "riley@work.example"], ["phone_number": "0100"], ["name": " "],
         ["phone_number": "ext."]],
        [true, true, true, true, true, false, false, false, false, false, false]
    ))
    func searchMatchesInsideTheSelection(fields: [String: String], matches: Bool) throws {
        home.phoneNumbers.append(CNLabeledValue(label: nil, value: CNPhoneNumber(stringValue: "ext.")))
        let found = try identifiers(call("search_contacts", fields, ids: [home.identifier]))
        #expect(found == (matches ? [home.identifier] : []))
    }

    @Test func reviewShowsAndRechecksTheRawCard() throws {
        let fields = ["contact_identifier": home.identifier]
        home.imageData = Data("private image".utf8)
        let selected = [home.identifier]

        let hidden = try review("delete_contact", fields, ids: [work.identifier])
        #expect(hidden.prepare()?.ok == false)
        #expect(hidden.previewJSON == nil)

        let photo = try review("delete_contact", fields, ids: selected)
        #expect(photo.prepare() == nil)
        let preview = try #require(photo.previewJSON)
        #expect(preview.contains("riley@home.example"))
        for secret in ["riley@work.example", "Jordan Hidden", "container-1",
                       Data("private image".utf8).base64EncodedString()]
        {
            #expect(preview.contains(secret) == false)
        }
        home.imageData = Data("changed image".utf8)
        #expect(photo.execute { true } == nil)

        let removed = try review("delete_contact", fields, ids: selected)
        #expect(removed.prepare() == nil)
        store.cards = [work]
        #expect(removed.execute { true } == nil)
        #expect(store.cards.count == 1)

        store.cards = [home, work]
        let allowed = try review("delete_contact", fields, ids: selected)
        #expect(allowed.prepare() == nil)
        #expect(store.cards.count == 2)
        #expect(allowed.execute { true }?.ok == true)
        #expect(store.cards.map(\.identifier) == [work.identifier])
    }

    @Test func settingsTellDuplicateCardsApart() throws {
        let cards = [
            BotResource(id: "3", title: "Riley Park"), BotResource(id: "1", title: "Riley Park"),
            BotResource(id: "2", title: "Riley Park"), BotResource(id: "4", title: "Avery"),
        ]
        var asked: [String] = []
        let choices = try LiveContactsStore.settingsChoices(cards, handles: { ids in
            asked += ids
            return [:]
        }, account: { ["1": "iCloud", "2": "iCloud", "3": "Google"][$0] })
        #expect(asked.sorted() == ["1", "2", "3"])
        #expect(choices.map(\.id) == ["4", "3", "1", "2"])
        #expect(choices.map(\.title) == [
            "Avery", "Riley Park – Google", "Riley Park – iCloud #1", "Riley Park – iCloud #2",
        ])
    }
}

extension ContactScopeTests {
    @Test(arguments: [("202-555-0100", "202-5550 ext. 100"), ("+1 202-555-0100", "+44 202-555-0100"),
                      ("+1 202-555-0100", "202-555-0100"), ("202-555-0100", "555-0100"),
                      ("555,1", "555;1"), ("555#", "555"), ("+1202", "1202"), ("020 7946 0102", "20 7946 0102")])
    func phoneSearchTellsSelectedCardsApart(first: String, second: String) throws {
        let phones = [(home, first), (work, second)]
        for (card, phone) in phones {
            card.phoneNumbers = [CNLabeledValue(label: nil, value: CNPhoneNumber(stringValue: phone))]
        }
        for (card, phone) in phones {
            let response = try call("search_contacts", ["phone_number": phone], ids: phones.map(\.0.identifier))
            #expect(try identifiers(response) == [card.identifier])
        }
    }

    /// Rust shortens lists for agents, so every native read of a selected card carries the same fields.
    /// Only photo bytes are left to get.
    @Test func listSearchAndGetReturnTheSameSelectedCardExceptPhotoBytes() throws {
        home.departmentName = "Design"
        home.phoneticGivenName = "Rye-lee"
        home.birthday = DateComponents(year: 1990, month: 4, day: 12)
        home.emailAddresses = [CNLabeledValue(label: CNLabelHome, value: "riley@home.example" as NSString)]
        home.imageData = Data("photo".utf8)
        let address = CNMutablePostalAddress()
        address.city = "Lisbon"
        home.postalAddresses = [CNLabeledValue(label: CNLabelHome, value: address)]

        let ids = [home.identifier]
        func json(_ operation: String, _ fields: [String: Any]) throws -> Any {
            let response = try call(operation, fields, ids: ids)
            try #require(response.ok, "\(response.errorJson ?? "")")
            return try JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8))
        }
        let detail = try json("get_contact", ["contact_identifier": home.identifier])
        let card = try #require(detail as? [String: Any])
        let photoKeys: Set = [CNContactImageDataKey, CNContactThumbnailImageDataKey]
        let cardKeys = try #require(store.cardFetchKeys.last)
        #expect(cardKeys.isSuperset(of: photoKeys))
        #expect(!cardKeys.contains(CNContactRelationsKey))
        #expect(card["image_data_available"] as? Bool == true)
        #expect(card["department_name"] as? String == "Design")
        #expect(card["phonetic_given_name"] as? String == "Rye-lee")
        #expect((card["birthday"] as? [String: Any])?["year"] as? Int == 1990)
        #expect(card["image_data"] as? String == Data("photo".utf8).base64EncodedString())
        #expect((card["postal_addresses"] as? [Any])?.count == 1)

        var expected = card
        expected["image_data"] = NSNull()
        expected["thumbnail_image_data"] = NSNull()
        let reads: [(String, [String: Any])] = [("list_contacts", [:]), ("search_contacts", ["name": "Riley"])]
        for (operation, fields) in reads {
            let result = try json(operation, fields)
            let found = try #require(result as? [[String: Any]])
            #expect(found.count == 1)
            let item = try #require(found.first)
            #expect(store.cardFetchKeys.last == cardKeys.subtracting(photoKeys), "\(operation)")
            #expect(Set(item.keys) == Set(card.keys), "\(operation)")
            #expect((item as NSDictionary).isEqual(to: expected), "\(operation)")
            #expect(item["image_data"] is NSNull, "\(operation)")
            #expect(item["thumbnail_image_data"] is NSNull, "\(operation)")
            #expect(item["contact_relations"] is NSNull, "\(operation)")
            #expect(item["container_identifier"] is NSNull, "\(operation)")
        }
    }

    @Test func aCardChangedWhileAnUpdateWaitsIsNotEdited() throws {
        let fields = ["contact_identifier": home.identifier, "given_name": "Morgan"]
        let update = try review("update_contact", fields, ids: [home.identifier, work.identifier])
        #expect(update.prepare() == nil)
        #expect(update.previewJSON?.contains("riley@home.example") == true)
        home.jobTitle = "Changed while waiting"
        let response = update.execute {
            Issue.record("A changed card must not reach authorization")
            return true
        }
        #expect(response == nil)
        #expect(store.cards.map(\.givenName) == ["Riley", "Riley"])
        #expect(store.cards.first?.jobTitle == "Changed while waiting")
    }

    @Test(arguments: [false, true])
    func aReviewedUpdateStillRequiresAuthorizationForItsCard(authorized: Bool) throws {
        let sibling = ContactsSerialization.contactJSONObject(from: work) as NSDictionary
        let fields = ["contact_identifier": home.identifier, "given_name": "Morgan"]
        let update = try review("update_contact", fields, ids: [home.identifier, work.identifier])
        #expect(update.prepare() == nil)
        #expect(store.cards.map(\.givenName) == ["Riley", "Riley"])
        let response = update.execute { authorized }
        #expect(response?.ok == (authorized ? true : nil))
        #expect(store.cards.map(\.identifier) == [home.identifier, work.identifier])
        #expect(store.cards.map(\.givenName) == [authorized ? "Morgan" : "Riley", "Riley"])
        let after = try #require(store.cards.last)
        #expect(sibling.isEqual(to: ContactsSerialization.contactJSONObject(from: after)))
    }

    /// Building a request reads nothing. The framework default merges linked cards.
    @Test func cardRequestsTurnUnificationOff() {
        let keys = [CNContactGivenNameKey as CNKeyDescriptor]
        #expect(CNContactFetchRequest(keysToFetch: keys).unifyResults)
        #expect(LiveContactsStore.rawCardRequest(keysToFetch: keys).unifyResults == false)
    }

    @Test func settingsHandlesListEmailsThenPhones() {
        home.emailAddresses.append(CNLabeledValue(label: nil, value: "riley@second.example" as NSString))
        #expect(LiveContactsStore.settingsHandles(of: home)
            == ["riley@home.example", "riley@second.example", "+1 (415) 555-0100"])
    }
}
