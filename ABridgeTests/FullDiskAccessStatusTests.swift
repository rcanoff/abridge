@testable import ABridge
import Foundation
import Testing

@Suite("FullDiskAccessStatus")
struct FullDiskAccessStatusTests {
    @Test
    func mapOpenedGrantsAccess() {
        let status = FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.opened)
        #expect(status == .granted)
        #expect(status.grantsAccess)
    }

    @Test
    func mapPermissionErrorsAreNotGranted() {
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EPERM)) == .notGranted)
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EACCES)) == .notGranted)
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EPERM)).grantsAccess == false)
    }

    @Test
    func mapMissingFileIsNotSetUp() {
        let status = FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(ENOENT))
        #expect(status == .notSetUp)
        #expect(status.displayName == "Open Notes or Messages once to check")
    }

    @Test
    func mapUnexpectedErrnoIsUnknown() {
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EIO)) == .unknown)
    }

    @Test
    func anyOpenedStoreGrantsTheSystemWideAccess() {
        #expect(FullDiskAccessStatusMapper.map([.posixError(ENOENT), .opened]) == .granted)
        #expect(FullDiskAccessStatusMapper.map([.posixError(EPERM), .opened]) == .granted)
    }

    @Test
    func permissionErrorOutranksMissingStores() {
        #expect(FullDiskAccessStatusMapper.map([.posixError(ENOENT), .posixError(EPERM)]) == .notGranted)
        #expect(FullDiskAccessStatusMapper.map([.posixError(EIO), .posixError(EACCES)]) == .notGranted)
    }

    @Test
    func onlyMissingStoresAreNotSetUpAndNoStoresAreUnknown() {
        #expect(FullDiskAccessStatusMapper.map([.posixError(ENOENT), .posixError(ENOENT)]) == .notSetUp)
        #expect(FullDiskAccessStatusMapper.map([.posixError(ENOENT), .posixError(EIO)]) == .unknown)
        #expect(FullDiskAccessStatusMapper.map([ProtectedStoreProbeOutcome]()) == .unknown)
    }

    @Test
    func probedStoresAreNotesAndMessages() {
        let paths = ProtectedStoreLocation.all.map(\.path)
        #expect(paths.count == 2)
        #expect(paths[0].hasSuffix("Library/Group Containers/group.com.apple.notes/NoteStore.sqlite"))
        #expect(paths[1].hasSuffix("Library/Messages/chat.db"))
    }

    @Test
    func openerReportsOpenedMissingAndUnreadableFiles() throws {
        let directory = FileManager.default.temporaryDirectory
        let readable = directory.appending(path: "store-probe-\(UUID().uuidString)")
        let missing = directory.appending(path: "store-missing-\(UUID().uuidString)")
        #expect(FileManager.default.createFile(atPath: readable.path, contents: Data("store".utf8)))
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: readable.path)
            try? FileManager.default.removeItem(at: readable)
        }

        #expect(ProtectedStoreOpener.probe(readable) == .opened)
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreOpener.probe(readable)) == .granted)

        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: readable.path)
        #expect(ProtectedStoreOpener.probe(readable) == .posixError(EACCES))

        #expect(ProtectedStoreOpener.probe(missing) == .posixError(ENOENT))
        #expect(FullDiskAccessStatusMapper.map(ProtectedStoreOpener.probe(missing)) == .notSetUp)
    }

    @Test
    @MainActor
    func serviceMapsInjectedProbe() {
        let service = FullDiskAccessService(storeURLs: [URL(filePath: "/tmp/unused-store")]) { _ in
            .posixError(EPERM)
        }
        #expect(service.currentStatus() == .notGranted)
    }

    @Test
    @MainActor
    func serviceGrantsWhenAnyProbedStoreOpens() {
        let notes = URL(filePath: "/tmp/unused-notes-store")
        let messages = URL(filePath: "/tmp/unused-messages-store")
        let service = FullDiskAccessService(storeURLs: [notes, messages]) { url in
            url == messages ? .opened : .posixError(ENOENT)
        }
        #expect(service.currentStatus() == .granted)
    }
}
