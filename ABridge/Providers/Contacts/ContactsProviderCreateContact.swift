@preconcurrency import Contacts
import Foundation

extension ContactsProvider {
    struct CreateContactArguments {
        let containerIdentifier: String
        let contact: CNMutableContact
    }

    func createContact(payloadJson: String) -> ProviderResponse {
        guard isWriteAuthorized else {
            return errorResponse(code: "permission_denied", message: "Contacts write access not granted")
        }

        do {
            let arguments = try parseCreateContactArguments(payloadJson)
            let saved = try store.createContact(
                in: arguments.containerIdentifier,
                contact: arguments.contact,
                review: review
            )
            let payload = try ContactsSerialization.jsonString(
                from: contactJSONObject(from: saved, containerIdentifier: arguments.containerIdentifier)
            )
            return ProviderResponse(ok: true, payloadJson: payload, errorJson: nil)
        } catch let error as ContactsProviderError {
            return providerErrorResponse(from: error)
        } catch {
            return providerError(from: error)
        }
    }

    var isWriteAuthorized: Bool {
        ContactsPermissionStatusMapper.map(store.contactsAuthorizationStatus()).grantsWriteAccess
    }

    func parseCreateContactArguments(_ payloadJson: String) throws -> CreateContactArguments {
        let dictionary: [String: Any]
        if payloadJson.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            dictionary = [:]
        } else {
            guard let data = payloadJson.data(using: .utf8) else {
                throw ContactsProviderError.invalidArguments("Arguments must be valid UTF-8")
            }
            dictionary = try parseJSONObject(from: data)
        }

        // Apple Contacts policy: at least one name field (not pure JSON Schema required-key).
        guard hasNonEmptyTrimmedName(in: dictionary) else {
            throw ContactsProviderError.invalidArguments(
                "At least one of given_name, family_name, or organization_name is required"
            )
        }

        let containerIdentifier = resolvedContainerIdentifier(in: dictionary)
        let contact = try ContactsDeserialization.mutableContact(from: dictionary)
        return CreateContactArguments(containerIdentifier: containerIdentifier, contact: contact)
    }

    private func hasNonEmptyTrimmedName(in dictionary: [String: Any]) -> Bool {
        ["given_name", "family_name", "organization_name"].contains { key in
            guard let value = dictionary[key] as? String else { return false }
            return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }
}
