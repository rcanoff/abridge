@testable import ABridge
import Foundation

@MainActor
final class MockFullDiskAccessService: FullDiskAccessChecking {
    var status: FullDiskAccessStatus = .notGranted

    func currentStatus() -> FullDiskAccessStatus {
        status
    }
}
