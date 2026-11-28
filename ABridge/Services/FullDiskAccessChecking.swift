import Foundation

@MainActor
protocol FullDiskAccessChecking {
    func currentStatus() -> FullDiskAccessStatus
}
