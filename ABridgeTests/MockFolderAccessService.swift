@testable import ABridge
import Foundation

@MainActor
final class MockFolderAccessService: FolderAccessChecking {
    var statuses: [AppFolder: FolderAccessStatus] = [:]
    var requests: [AppFolder] = []

    func currentStatus(for folder: AppFolder) -> FolderAccessStatus {
        statuses[folder] ?? .notGranted
    }

    func requestAccess(to folder: AppFolder) async throws {
        requests.append(folder)
        statuses[folder] = .granted
    }

    func forget(_ folder: AppFolder) {
        statuses[folder] = .notGranted
    }

    func suspend() {}
}
