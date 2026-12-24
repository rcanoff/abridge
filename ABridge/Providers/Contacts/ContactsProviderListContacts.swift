@preconcurrency import Contacts
import Foundation

extension ContactsProvider {
    func listContacts(payloadJson: String) -> ProviderResponse {
        guard isAuthorized else {
            return errorResponse(code: "permission_denied", message: "Contacts access not granted")
        }

        do {
            let containerIdentifier = try parseContainerIdentifierArguments(payloadJson)
            let contacts = try store.fetchContacts(containerIdentifier: containerIdentifier)
            return try contactsResponse(contacts, containerIdentifier: containerIdentifier)
        } catch let error as ContactsProviderError {
            return providerErrorResponse(from: error)
        } catch {
            return providerError(from: error)
        }
    }

    func contactsResponse(_ contacts: [CNContact], containerIdentifier: String?) throws -> ProviderResponse {
        let isSelection = store is SelectedContactsStore
        let objects = contacts.map { contact in
            // Same fields as get, except the photo bytes, which are not fetched for a list.
            if isSelection { return contactJSONObject(from: contact, includingPhotos: false) }
            var object = ContactsSerialization.listContactJSONObject(from: contact)
            if let resolved = containerIdentifier ?? store.containerIdentifiers(forContact: contact.identifier).first {
                object["container_identifier"] = resolved
            }
            return object
        }
        let payload = try ContactsSerialization.jsonString(from: objects)
        return ProviderResponse(ok: true, payloadJson: payload, errorJson: nil)
    }

    private func parseContainerIdentifierArguments(_ payloadJson: String) throws -> String? {
        guard !payloadJson.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }

        guard let data = payloadJson.data(using: .utf8) else {
            throw ContactsProviderError.invalidArguments("Arguments must be valid UTF-8")
        }

        let dictionary = try parseJSONObject(from: data)

        guard dictionary.keys.contains("container_identifier") else {
            return nil
        }

        if let containerIdentifier = dictionary["container_identifier"] as? String {
            return containerIdentifier
        }

        if dictionary["container_identifier"] is NSNull {
            return nil
        }

        throw ContactsProviderError.invalidArguments("container_identifier must be a string or null")
    }

    func listContainers(payloadJson _: String) -> ProviderResponse {
        guard isAuthorized else {
            return errorResponse(code: "permission_denied", message: "Contacts access not granted")
        }

        do {
            let containers = try store.listContainers()
            let payloadObjects: [[String: Any]] = containers.map { container in
                var object: [String: Any] = [
                    "identifier": container.identifier,
                    "name": container.name,
                    "type": container.type,
                ]
                if container.isDefault {
                    object["is_default"] = true
                }
                return object
            }
            let payload = try ContactsSerialization.jsonString(from: payloadObjects)
            return ProviderResponse(ok: true, payloadJson: payload, errorJson: nil)
        } catch let error as ContactsProviderError {
            return providerErrorResponse(from: error)
        } catch {
            return providerError(from: error)
        }
    }
}
