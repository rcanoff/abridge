@MainActor
struct OSAccessGrantSnapshot: Equatable {
    var reminders: Bool
    var events: Bool
    var contacts: Bool
    var contactsWrite: Bool
    var location: Bool
    var folders: [AppFolder: FolderAccessStatus]
    var notesAutomationAllowsWrite: Bool
    var messagesAutomationAllowsWrite: Bool

    init(from appStore: AppStore) {
        reminders = appStore.permissionStatus.grantsReadAccess
        events = appStore.calendarPermissionStatus.grantsReadAccess
        contacts = appStore.contactsPermissionStatus.grantsReadAccess
        contactsWrite = appStore.contactsPermissionStatus.grantsWriteAccess
        location = appStore.locationPermissionStatus.grantsReadAccess
        folders = appStore.folderAccess
        notesAutomationAllowsWrite = appStore.notesAutomationStatus == .granted
        messagesAutomationAllowsWrite = appStore.messagesAutomationStatus == .granted
    }

    func hasAccess(to folder: AppFolder) -> Bool {
        folders[folder]?.grantsAccess == true
    }

    var notesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            folderGranted: hasAccess(to: .notes),
            automationAllowsWrite: notesAutomationAllowsWrite
        )
    }

    var messagesGrant: ScriptedAppAccessGrant {
        ScriptedAppAccessGrant(
            folderGranted: hasAccess(to: .messages),
            automationAllowsWrite: messagesAutomationAllowsWrite
        )
    }
}
