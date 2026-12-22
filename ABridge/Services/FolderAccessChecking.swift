import Foundation

@MainActor
protocol FolderAccessChecking {
    func currentStatus(for folder: AppFolder) -> FolderAccessStatus
    func requestAccess(to folder: AppFolder) async throws
    func forget(_ folder: AppFolder)
    func suspend()
}
