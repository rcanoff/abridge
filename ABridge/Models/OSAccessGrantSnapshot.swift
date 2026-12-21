@MainActor
struct OSAccessGrantSnapshot: Equatable {
    var reminders: Bool
    var events: Bool
    var contacts: Bool
    var contactsWrite: Bool
    var location: Bool
    var fullDiskAccess: Bool
    var notesAutomationAllowsWrite: Bool
    var messagesAutomationAllowsWrite: Bool

    init(from appStore: AppStore) {
        reminders = appStore.permissionStatus.grantsReadAccess
        events = appStore.calendarPermissionStatus.grantsReadAccess
        contacts = appStore.contactsPermissionStatus.grantsReadAccess
        contactsWrite = appStore.contactsPermissionStatus.grantsWriteAccess
        location = appStore.locationPermissionStatus.grantsReadAccess
        fullDiskAccess = appStore.fullDiskAccessStatus.grantsAccess
        notesAutomationAllowsWrite = appStore.notesAutomationStatus == .granted
        messagesAutomationAllowsWrite = appStore.messagesAutomationStatus == .granted
    }

    var notesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            fullDiskAccessGranted: fullDiskAccess,
            automationAllowsWrite: notesAutomationAllowsWrite
        )
    }

    var messagesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            fullDiskAccessGranted: fullDiskAccess,
            automationAllowsWrite: messagesAutomationAllowsWrite
        )
    }
}
