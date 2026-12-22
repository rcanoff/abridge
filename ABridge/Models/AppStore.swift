import AppKit
import Foundation
import Observation

@Observable
@MainActor
final class AppStore {
    private(set) var permissionStatus: RemindersPermissionStatus = .unknown
    private(set) var isRequestingPermission = false
    private(set) var calendarPermissionStatus: EventsPermissionStatus = .unknown
    private(set) var isRequestingCalendarPermission = false
    private(set) var contactsPermissionStatus: ContactsPermissionStatus = .unknown
    private(set) var isRequestingContactsPermission = false
    private(set) var locationPermissionStatus: LocationPermissionStatus = .unknown
    private(set) var isRequestingLocationPermission = false
    private(set) var folderAccess: [AppFolder: FolderAccessStatus] = [:]
    private(set) var isChoosingFolder = false
    private(set) var notesAutomationStatus: AutomationStatus = .unknown
    private(set) var isRequestingNotesAutomation = false
    private(set) var messagesAutomationStatus: AutomationStatus = .unknown
    private(set) var isRequestingMessagesAutomation = false
    private(set) var isRequestingAllPendingAccess = false
    private(set) var lastError: String?

    private let permissionService: any RemindersPermissionChecking
    private let eventsPermissionService: any EventsPermissionChecking
    private let contactsPermissionService: any ContactsPermissionChecking
    private let locationPermissionService: any LocationPermissionChecking
    private let folderAccessService: any FolderAccessChecking
    private let notesAutomationService: any AutomationChecking
    private let messagesAutomationService: any AutomationChecking
    private let experimentalFeaturesEnabled: () -> Bool
    private let urlOpener: any URLOpening

    /// True when any OS-backed permission can still show a system prompt (`notDetermined` / `unknown`).
    var hasPendingOSAccessRequest: Bool {
        Self.isStillRequestable(permissionStatus)
            || Self.isStillRequestable(calendarPermissionStatus)
            || Self.isStillRequestable(contactsPermissionStatus)
            || Self.isStillRequestable(locationPermissionStatus)
            || (experimentalFeaturesEnabled() && hasPendingAutomation)
    }

    private var hasPendingAutomation: Bool {
        Self.isStillRequestable(notesAutomationStatus) || Self.isStillRequestable(messagesAutomationStatus)
    }

    /// True while any single or batch OS access request is in flight.
    var isRequestingAnyOSAccess: Bool {
        isRequestingAllPendingAccess
            || isRequestingPermission
            || isRequestingCalendarPermission
            || isRequestingContactsPermission
            || isRequestingLocationPermission
            || isRequestingNotesAutomation
            || isRequestingMessagesAutomation
            || isChoosingFolder
    }

    /// The folder and Automation services have no defaults: their real checks touch TCC
    /// and other apps, so every caller (tests included) picks them explicitly.
    init(
        permissionService: any RemindersPermissionChecking = RemindersPermissionService(),
        eventsPermissionService: any EventsPermissionChecking = EventsPermissionService(),
        contactsPermissionService: any ContactsPermissionChecking = ContactsPermissionService(),
        locationPermissionService: any LocationPermissionChecking = LocationPermissionService(),
        folderAccessService: any FolderAccessChecking,
        notesAutomationService: any AutomationChecking,
        messagesAutomationService: any AutomationChecking,
        experimentalFeaturesEnabled: @escaping () -> Bool,
        urlOpener: any URLOpening = NSWorkspace.shared
    ) {
        self.permissionService = permissionService
        self.eventsPermissionService = eventsPermissionService
        self.contactsPermissionService = contactsPermissionService
        self.locationPermissionService = locationPermissionService
        self.folderAccessService = folderAccessService
        self.notesAutomationService = notesAutomationService
        self.messagesAutomationService = messagesAutomationService
        self.experimentalFeaturesEnabled = experimentalFeaturesEnabled
        self.urlOpener = urlOpener
    }

    func refreshStatus() {
        lastError = nil
        permissionStatus = permissionService.currentStatus()
        calendarPermissionStatus = eventsPermissionService.currentStatus()
        contactsPermissionStatus = contactsPermissionService.currentStatus()
        locationPermissionStatus = locationPermissionService.currentStatus()
        let experimental = experimentalFeaturesEnabled()
        refreshFolders()
        notesAutomationStatus = experimental ? notesAutomationService.currentStatus() : .unknown
        messagesAutomationStatus = experimental ? messagesAutomationService.currentStatus() : .unknown
    }

    func refreshCalendarStatus() {
        lastError = nil
        calendarPermissionStatus = eventsPermissionService.currentStatus()
    }

    func refreshContactsStatus() {
        lastError = nil
        contactsPermissionStatus = contactsPermissionService.currentStatus()
    }

    func refreshLocationStatus() {
        lastError = nil
        locationPermissionStatus = locationPermissionService.currentStatus()
    }

    func requestAccess() async {
        guard !isRequestingPermission else { return }

        isRequestingPermission = true
        lastError = nil

        defer { isRequestingPermission = false }

        do {
            permissionStatus = try await permissionService.requestAccess()
        } catch {
            refreshStatus()
            lastError = error.localizedDescription
        }
    }

    func requestCalendarAccess() async {
        guard !isRequestingCalendarPermission else { return }

        isRequestingCalendarPermission = true
        lastError = nil

        defer { isRequestingCalendarPermission = false }

        do {
            calendarPermissionStatus = try await eventsPermissionService.requestAccess()
        } catch {
            refreshCalendarStatus()
            lastError = error.localizedDescription
        }
    }

    func requestContactsAccess() async {
        guard !isRequestingContactsPermission else { return }

        isRequestingContactsPermission = true
        lastError = nil

        defer { isRequestingContactsPermission = false }

        do {
            contactsPermissionStatus = try await contactsPermissionService.requestAccess()
        } catch {
            refreshContactsStatus()
            lastError = error.localizedDescription
        }
    }

    func requestLocationAccess() async {
        guard !isRequestingLocationPermission else { return }

        isRequestingLocationPermission = true
        lastError = nil

        defer { isRequestingLocationPermission = false }

        do {
            locationPermissionStatus = try await locationPermissionService.requestAccess()
        } catch {
            refreshLocationStatus()
            lastError = error.localizedDescription
        }
    }

    /// Sequentially requests remaining OS privacy prompts:
    /// Reminders → Calendars → Contacts → Location → Notes automation → Messages automation.
    /// Skips already decided statuses; stops on first error (`lastError`). Does not change MCP capability toggles.
    func requestAllPendingAccess() async {
        guard !isRequestingAllPendingAccess, hasPendingOSAccessRequest else { return }

        isRequestingAllPendingAccess = true
        defer { isRequestingAllPendingAccess = false }

        if await failedPendingRequest(Self.isStillRequestable(permissionStatus), requestAccess) {
            return
        }
        if await failedPendingRequest(Self.isStillRequestable(calendarPermissionStatus), requestCalendarAccess) {
            return
        }
        if await failedPendingRequest(Self.isStillRequestable(contactsPermissionStatus), requestContactsAccess) {
            return
        }
        if await failedPendingRequest(Self.isStillRequestable(locationPermissionStatus), requestLocationAccess) {
            return
        }
        guard experimentalFeaturesEnabled() else { return }
        if await failedPendingRequest(Self.isStillRequestable(notesAutomationStatus), requestNotesAutomationAccess) {
            return
        }
        if await failedPendingRequest(
            Self.isStillRequestable(messagesAutomationStatus),
            requestMessagesAutomationAccess
        ) {
            return
        }
    }

    static func isStillRequestable(_ status: RemindersPermissionStatus) -> Bool {
        switch status {
        case .unknown, .notDetermined: true
        case .authorized, .writeOnly, .denied, .restricted: false
        }
    }

    static func isStillRequestable(_ status: EventsPermissionStatus) -> Bool {
        switch status {
        case .unknown, .notDetermined: true
        case .authorized, .writeOnly, .denied, .restricted: false
        }
    }

    static func isStillRequestable(_ status: ContactsPermissionStatus) -> Bool {
        switch status {
        case .unknown, .notDetermined: true
        case .authorized, .limited, .denied, .restricted: false
        }
    }

    static func isStillRequestable(_ status: LocationPermissionStatus) -> Bool {
        switch status {
        case .unknown, .notDetermined: true
        case .authorized, .authorizedAlways, .denied, .restricted: false
        }
    }

    static func isStillRequestable(_ status: AutomationStatus) -> Bool {
        switch status {
        case .unknown, .notDetermined: true
        case .granted, .denied: false
        }
    }

    func openRemindersPrivacySettings() {
        guard let url = URL(
            string: "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Reminders"
        ), urlOpener.open(url) else {
            lastError = "Unable to open Reminders privacy settings."
            return
        }

        lastError = nil
    }

    func openCalendarPrivacySettings() {
        guard let url = URL(
            string: "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Calendars"
        ), urlOpener.open(url) else {
            lastError = "Unable to open Calendars privacy settings."
            return
        }

        lastError = nil
    }

    func openContactsPrivacySettings() {
        guard let url = URL(
            string: "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Contacts"
        ), urlOpener.open(url) else {
            lastError = "Unable to open Contacts privacy settings."
            return
        }

        lastError = nil
    }

    func openLocationPrivacySettings() {
        guard let url = URL(
            string: "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocationServices"
        ), urlOpener.open(url) else {
            lastError = "Unable to open Location privacy settings."
            return
        }

        lastError = nil
    }
}

extension AppStore {
    private func failedPendingRequest(_ pending: Bool, _ request: () async -> Void) async -> Bool {
        guard pending else { return false }
        await request()
        return lastError != nil
    }

    func refreshNotesStatus() {
        guard experimentalFeaturesEnabled() else { return }
        lastError = nil
        folderAccess[.notes] = folderAccessService.currentStatus(for: .notes)
        notesAutomationStatus = notesAutomationService.currentStatus()
    }

    func refreshMessagesStatus() {
        guard experimentalFeaturesEnabled() else { return }
        lastError = nil
        folderAccess[.messages] = folderAccessService.currentStatus(for: .messages)
        folderAccess[.attachments] = folderAccessService.currentStatus(for: .attachments)
        messagesAutomationStatus = messagesAutomationService.currentStatus()
    }

    func requestNotesAutomationAccess() async {
        guard experimentalFeaturesEnabled(), !isRequestingNotesAutomation else { return }

        isRequestingNotesAutomation = true
        lastError = nil

        defer { isRequestingNotesAutomation = false }

        do {
            notesAutomationStatus = try await notesAutomationService.requestAccess()
        } catch {
            refreshNotesStatus()
            lastError = error.localizedDescription
        }
    }

    func requestMessagesAutomationAccess() async {
        guard experimentalFeaturesEnabled(), !isRequestingMessagesAutomation else { return }

        isRequestingMessagesAutomation = true
        lastError = nil

        defer { isRequestingMessagesAutomation = false }

        do {
            messagesAutomationStatus = try await messagesAutomationService.requestAccess()
        } catch {
            refreshMessagesStatus()
            lastError = error.localizedDescription
        }
    }

    private func refreshFolders() {
        guard experimentalFeaturesEnabled() else {
            folderAccessService.suspend()
            folderAccess.removeAll()
            return
        }
        for folder in AppFolder.allCases {
            folderAccess[folder] = folderAccessService.currentStatus(for: folder)
        }
    }

    func requestFolderAccess(_ folder: AppFolder) async {
        guard experimentalFeaturesEnabled(), !isRequestingAnyOSAccess else { return }
        isChoosingFolder = true
        lastError = nil
        defer { isChoosingFolder = false }
        do {
            try await folderAccessService.requestAccess(to: folder)
        } catch {
            lastError = error.localizedDescription
        }
        refreshFolders()
    }

    func forgetFolder(_ folder: AppFolder) {
        guard !isRequestingAnyOSAccess, folderAccess[folder]?.grantsAccess == true else { return }
        lastError = nil
        folderAccessService.forget(folder)
        refreshFolders()
    }

    func openAutomationPrivacySettings() {
        openPrivacySettings(
            urlString: PrivacySettingsURL.automation,
            failureMessage: "Unable to open Automation settings."
        )
    }

    private func openPrivacySettings(urlString: String, failureMessage: String) {
        guard let url = URL(string: urlString), urlOpener.open(url) else {
            lastError = failureMessage
            return
        }
        lastError = nil
    }
}
