import AppKit
import CoreServices
import Foundation

enum PrivacySettingsURL {
    static let fullDiskAccess =
        "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
    static let automation =
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
}

/// An app ABridge writes through by scripting it, the way the Rust JXA scripts do.
struct AutomationTarget: Sendable, Equatable {
    let bundleIdentifier: String
    /// A JXA read that makes the app answer an Apple event, so macOS shows its consent panel for
    /// ABridge. JXA answers `name()` locally without sending an event, so the read is a count.
    let consentScript: String

    static let notes = AutomationTarget(
        bundleIdentifier: "com.apple.Notes",
        consentScript: "Application('Notes').accounts.length"
    )

    static let messages = AutomationTarget(
        bundleIdentifier: "com.apple.MobileSMS",
        consentScript: "Application('com.apple.MobileSMS').accounts.length"
    )
}

enum AutomationPermission {
    /// Reads the stored consent without prompting.
    static func determine(_ target: AutomationTarget) -> OSStatus {
        let descriptor = NSAppleEventDescriptor(bundleIdentifier: target.bundleIdentifier)
        return AEDeterminePermissionToAutomateTarget(
            descriptor.aeDesc,
            AEEventClass(kAECoreSuite),
            AEEventID(kAEGetData),
            false
        )
    }

    /// Runs the target's consent script through `osascript`, the same path the Rust JXA writes use,
    /// so macOS shows its consent panel for ABridge. `AEDeterminePermissionToAutomateTarget` with
    /// `askUserIfNeeded` never prompts for this app ("Policy disallows prompt"). Blocks until the
    /// user answers.
    static func sendConsentEvent(_ target: AutomationTarget) throws {
        let process = Process()
        process.executableURL = URL(filePath: "/usr/bin/osascript")
        process.arguments = ["-l", "JavaScript", "-e", target.consentScript]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
    }

    @MainActor
    static func launchIfNeeded(_ target: AutomationTarget) async throws {
        let alreadyRunning = NSWorkspace.shared.runningApplications.contains { application in
            application.bundleIdentifier == target.bundleIdentifier
        }
        guard !alreadyRunning,
              let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: target.bundleIdentifier)
        else {
            return
        }

        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = false
        _ = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
    }
}

@MainActor
final class AutomationService: AutomationChecking {
    typealias PermissionDeterminer = @Sendable () -> OSStatus
    typealias ConsentEventSender = @Sendable () throws -> Void
    typealias AppLauncher = @MainActor () async throws -> Void

    /// How long `currentStatus()` waits for the system's answer before reporting `.unknown`.
    nonisolated static let statusDeadline: Duration = .seconds(1)

    private let permissionProbe: BoundedPermissionProbe
    private let sendConsentEvent: ConsentEventSender
    private let launchAppIfNeeded: AppLauncher

    init(
        determinePermission: @escaping PermissionDeterminer,
        sendConsentEvent: @escaping ConsentEventSender,
        launchAppIfNeeded: @escaping AppLauncher,
        statusDeadline: Duration = AutomationService.statusDeadline
    ) {
        permissionProbe = BoundedPermissionProbe(deadline: statusDeadline, determine: determinePermission)
        self.sendConsentEvent = sendConsentEvent
        self.launchAppIfNeeded = launchAppIfNeeded
    }

    convenience init(target: AutomationTarget) {
        self.init(
            determinePermission: { AutomationPermission.determine(target) },
            sendConsentEvent: { try AutomationPermission.sendConsentEvent(target) },
            launchAppIfNeeded: { try await AutomationPermission.launchIfNeeded(target) }
        )
    }

    /// Waits at most `statusDeadline` on the main actor. A check that hasn't answered yet is
    /// `.unknown`, which never blocks writes: Rust reports a real refusal as `automation_denied`.
    func currentStatus() -> AutomationStatus {
        permissionProbe.currentResult().map(AutomationStatusMapper.map) ?? .unknown
    }

    func requestAccess() async throws -> AutomationStatus {
        try await launchAppIfNeeded()
        let sendConsentEvent = sendConsentEvent
        // The event waits while the consent panel is up; keep it off the main actor.
        try await Task.detached {
            try sendConsentEvent()
        }.value
        return currentStatus()
    }
}
