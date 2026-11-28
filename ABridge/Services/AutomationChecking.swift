import Foundation

@MainActor
protocol AutomationChecking {
    func currentStatus() -> AutomationStatus
    func requestAccess() async throws -> AutomationStatus
}
