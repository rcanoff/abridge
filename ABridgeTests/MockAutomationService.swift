@testable import ABridge
import Foundation

@MainActor
final class MockAutomationService: AutomationChecking {
    var status: AutomationStatus = .denied
    var requestResult: Result<AutomationStatus, Error> = .success(.granted)
    private(set) var requestCallCount = 0

    func currentStatus() -> AutomationStatus {
        status
    }

    func requestAccess() async throws -> AutomationStatus {
        requestCallCount += 1
        let result = try requestResult.get()
        status = result
        return result
    }
}
