import Foundation

struct ScriptedAppCapabilityAccess: Equatable {
    var sendsAll: Bool
    var blocksWrites: Bool
}

/// Which capability IDs of an app without a public framework (Notes, Messages) the server may
/// receive for a Full Disk Access and Automation pair. Reads open the app's store, so they need
/// Full Disk Access; writes also script the app, so they stop once its Automation is denied.
struct ScriptedAppCapabilityGate: Sendable {
    let readCapabilityIDs: Set<String>
    let writeCapabilityIDs: Set<String>

    static let notes = ScriptedAppCapabilityGate(
        readCapabilityIDs: ["notes.read", "notes.search"],
        writeCapabilityIDs: ["notes.create", "notes.edit", "notes.delete"]
    )

    static let messages = ScriptedAppCapabilityGate(
        readCapabilityIDs: ["messages.read", "messages.search"],
        writeCapabilityIDs: ["messages.send"]
    )

    func isWrite(_ capabilityID: String) -> Bool {
        writeCapabilityIDs.contains(capabilityID)
    }

    func shouldSend(
        capabilityID: String,
        fullDiskAccessGranted: Bool,
        automationDenied: Bool
    ) -> Bool {
        guard fullDiskAccessGranted else { return false }
        if readCapabilityIDs.contains(capabilityID) {
            return true
        }
        if writeCapabilityIDs.contains(capabilityID) {
            return !automationDenied
        }
        return false
    }

    func serverCapabilityIDs(
        enabled: [String],
        fullDiskAccessGranted: Bool,
        automationDenied: Bool
    ) -> [String] {
        enabled.filter { capabilityID in
            shouldSend(
                capabilityID: capabilityID,
                fullDiskAccessGranted: fullDiskAccessGranted,
                automationDenied: automationDenied
            )
        }
    }

    func access(
        for capabilityIDs: [String],
        fullDiskAccessGranted: Bool,
        automationDenied: Bool
    ) -> ScriptedAppCapabilityAccess {
        let sendsAll = capabilityIDs.allSatisfy { capabilityID in
            shouldSend(
                capabilityID: capabilityID,
                fullDiskAccessGranted: fullDiskAccessGranted,
                automationDenied: automationDenied
            )
        }
        let blocksWrites = capabilityIDs.contains { capabilityID in
            isWrite(capabilityID) && fullDiskAccessGranted && automationDenied
        }
        return ScriptedAppCapabilityAccess(sendsAll: sendsAll, blocksWrites: blocksWrites)
    }
}

/// Full Disk Access and one app's Automation as they affect which of its capabilities the server may receive.
struct ScriptedAppAccessGrant: Equatable {
    var fullDiskAccessGranted: Bool
    var automationAllowsWrite: Bool
}

/// When a scripted app's OS-grant change must be pushed to the running server.
enum ScriptedAppAccessGrantReconciliation {
    /// True when the app's effective grant changed in either direction and saved caps must be re-sent.
    /// Other providers stay gain-only; this decision covers only the scripted apps (Notes, Messages).
    static func shouldReapply(
        previous: ScriptedAppAccessGrant,
        current: ScriptedAppAccessGrant,
        requiresAccess: Bool,
        requiresWriteAccess: Bool
    ) -> Bool {
        if previous.fullDiskAccessGranted != current.fullDiskAccessGranted, requiresAccess {
            return true
        }
        let automationWriteChanged = previous.automationAllowsWrite != current.automationAllowsWrite
        return automationWriteChanged && current.fullDiskAccessGranted && requiresWriteAccess
    }
}
