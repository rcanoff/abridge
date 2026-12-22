import Foundation

struct ScriptedAppCapabilityAccess: Equatable {
    var sendsAll: Bool
    var blocksWrites: Bool
}

/// Reads require the corresponding app’s folder. Mutations also require Automation for that app.
struct ScriptedAppCapabilityGate {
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
        folderGranted: Bool,
        automationDenied: Bool
    ) -> Bool {
        guard folderGranted else { return false }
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
        folderGranted: Bool,
        automationDenied: Bool
    ) -> [String] {
        enabled.filter { capabilityID in
            shouldSend(
                capabilityID: capabilityID,
                folderGranted: folderGranted,
                automationDenied: automationDenied
            )
        }
    }

    func access(
        for capabilityIDs: [String],
        folderGranted: Bool,
        automationDenied: Bool
    ) -> ScriptedAppCapabilityAccess {
        let sendsAll = capabilityIDs.allSatisfy { capabilityID in
            shouldSend(
                capabilityID: capabilityID,
                folderGranted: folderGranted,
                automationDenied: automationDenied
            )
        }
        let blocksWrites = capabilityIDs.contains { capabilityID in
            isWrite(capabilityID) && folderGranted && automationDenied
        }
        return ScriptedAppCapabilityAccess(sendsAll: sendsAll, blocksWrites: blocksWrites)
    }
}

/// Effective access for one scripted app, independent of the other app’s grants.
struct ScriptedAppAccessGrant: Equatable {
    var folderGranted: Bool
    var automationAllowsWrite: Bool
}

/// When a scripted app's OS-grant change must be pushed to the running server.
enum ScriptedAppAccessGrantReconciliation {
    /// True when the app's effective grant changed in either direction and saved caps must be re-sent.
    /// The two grant types are independent: losing Automation must not disable reads.
    static func shouldReapply(
        previous: ScriptedAppAccessGrant,
        current: ScriptedAppAccessGrant,
        requiresAccess: Bool,
        requiresWriteAccess: Bool
    ) -> Bool {
        if previous.folderGranted != current.folderGranted, requiresAccess {
            return true
        }
        let automationWriteChanged = previous.automationAllowsWrite != current.automationAllowsWrite
        return automationWriteChanged && current.folderGranted && requiresWriteAccess
    }
}
