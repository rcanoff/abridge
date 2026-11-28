@testable import ABridge
import Testing

@Suite("ProviderPermissionPresentation")
struct ProviderPermissionPresentationTests {
    @Test
    func statusNotInUseWhenNoCaps() {
        let status = ProviderPermissionStatus.compute(
            checkedShippedCount: 0,
            needsOSAccess: true,
            osGrantsReadAccess: false,
            osIsDeniedOrRestricted: false
        )
        #expect(status == .notInUse)
    }

    @Test
    func statusReadyWhenCapsAndAuthorized() {
        let status = ProviderPermissionStatus.compute(
            checkedShippedCount: 3,
            needsOSAccess: true,
            osGrantsReadAccess: true,
            osIsDeniedOrRestricted: false
        )
        #expect(status == .ready)
    }

    @Test
    func statusNeedsAccessWhenNotDetermined() {
        let status = ProviderPermissionStatus.compute(
            checkedShippedCount: 2,
            needsOSAccess: true,
            osGrantsReadAccess: false,
            osIsDeniedOrRestricted: false
        )
        #expect(status == .needsAccess)
    }

    @Test
    func statusBlockedWhenDenied() {
        let status = ProviderPermissionStatus.compute(
            checkedShippedCount: 1,
            needsOSAccess: true,
            osGrantsReadAccess: false,
            osIsDeniedOrRestricted: true
        )
        #expect(status == .blocked)
    }

    @Test
    func statusReadyForVisionWithoutOS() {
        let status = ProviderPermissionStatus.compute(
            checkedShippedCount: 2,
            needsOSAccess: false,
            osGrantsReadAccess: false,
            osIsDeniedOrRestricted: false
        )
        #expect(status == .ready)
    }

    @Test
    func notesProviderIsTitledNotesAndNeedsOSAccess() {
        #expect(ProviderPermissionKind.notes.title == "Notes")
        #expect(ProviderPermissionKind.notes.id == "notes")
        #expect(ProviderPermissionKind.notes.needsOSAccess)
        #expect(ProviderPermissionKind.notes.calendarSharingKind == nil)
    }

    @Test
    func messagesProviderNeedsOSAccessAndExplainsBothGrants() {
        #expect(ProviderPermissionKind.messages.title == "Messages")
        #expect(ProviderPermissionKind.messages.id == "messages")
        #expect(ProviderPermissionKind.messages.needsOSAccess)
        #expect(ProviderPermissionKind.messages.calendarSharingKind == nil)
        #expect(
            ProviderPermissionKind.messages.accessSummary
                == "Reading needs Full Disk Access. Sending asks to control Messages."
        )
        #expect(ProviderPermissionKind.mail.accessSummary == nil)
    }

    @Test
    func mailProviderNeedsNoOSAccess() {
        #expect(ProviderPermissionKind.mail.title == "Mail")
        #expect(ProviderPermissionKind.mail.id == "mail")
        #expect(!ProviderPermissionKind.mail.needsOSAccess)
        #expect(ProviderPermissionKind.mail.calendarSharingKind == nil)
        #expect(SettingsTab.mail.title == "Mail")
        #expect(SettingsDesign.symbol(for: .mail) == "envelope")
    }

    @Test
    func mailStatusWordsArePlain() {
        #expect(MailAccountStatusPresentation.stateTitle(.idle) == "Up to date")
        #expect(MailAccountStatusPresentation.stateTitle(.authFailed) == "Password rejected, change it to resume")
        #expect(MailAccountStatusPresentation.isProblem(.offline))
        #expect(!MailAccountStatusPresentation.isProblem(.syncing))
        let status = MailAccountStatus(
            identifier: "jpark001",
            state: .syncing,
            messageCount: 1,
            indexedCount: 0,
            lastSyncUtc: "2026-11-27T12:00:00Z",
            lastError: nil
        )
        #expect(MailAccountStatusPresentation.countsLine(status) == "1 message, 0 indexed for search")
        #expect(MailAccountStatusPresentation.lastSyncDate(status) != nil)
    }

    @Test
    func enableStateOffOnMixed() {
        #expect(ProviderEnableState.compute(checked: 0, checkedDefaultOn: 0, totalDefaultOn: 5) == .off)
        #expect(ProviderEnableState.compute(checked: 5, checkedDefaultOn: 5, totalDefaultOn: 5) == .on)
        #expect(ProviderEnableState.compute(checked: 2, checkedDefaultOn: 2, totalDefaultOn: 5) == .mixed)
    }

    @Test
    func enableStateIgnoresUncheckedOptInCapabilities() {
        // Read and Search checked, Send (opt-in) not: the switch still reads on.
        #expect(ProviderEnableState.compute(checked: 2, checkedDefaultOn: 2, totalDefaultOn: 2) == .on)
        // Only the opt-in capability checked: some tools are on, but not what the switch turns on.
        #expect(ProviderEnableState.compute(checked: 1, checkedDefaultOn: 0, totalDefaultOn: 2) == .mixed)
        #expect(ProviderEnableState.compute(checked: 0, checkedDefaultOn: 0, totalDefaultOn: 0) == .off)
    }
}
