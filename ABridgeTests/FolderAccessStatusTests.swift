@testable import ABridge
import Foundation
import Testing

@Suite("FolderAccessStatus")
struct FolderAccessStatusTests {
    @Test
    func mapOpenedGrantsAccess() {
        let status = FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.opened)
        #expect(status == .granted)
        #expect(status.grantsAccess)
    }

    @Test
    func mapPermissionErrorsAreNotGranted() {
        #expect(FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EPERM)) == .notGranted)
        #expect(FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EACCES)) == .notGranted)
        #expect(FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EPERM)).grantsAccess == false)
    }

    @Test
    func mapMissingFileIsNotSetUp() {
        let status = FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(ENOENT))
        #expect(status == .notSetUp)
    }

    @Test
    func mapUnexpectedErrnoIsUnknown() {
        #expect(FolderAccessStatusMapper.map(ProtectedStoreProbeOutcome.posixError(EIO)) == .unknown)
    }

    @Test
    @MainActor
    func rejectsParentSiblingAndMovedFolder() {
        let home = URL(filePath: "/Users/test", directoryHint: .isDirectory)
        let messages = AppFolder.messages.directory(in: home)
        #expect(AppFolder.messages.matches(messages, in: home))
        #expect(AppFolder.messages.matches(messages.deletingLastPathComponent(), in: home) == false)
        #expect(AppFolder.messages.matches(AppFolder.notes.directory(in: home), in: home) == false)
        #expect(AppFolder.attachments.matches(messages, in: home) == false)
        #expect(AppFolder.attachments.matches(messages.appending(path: "Attachments"), in: home))
        #expect(AppFolder.notes.matches(URL(filePath: "/Users/other/Library/Group Containers/group.com.apple.notes"),
                                        in: home) == false)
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
        #expect(FolderAccessStatusMapper.map(ProtectedStoreOpener.probe(readable)) == .granted)

        try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: readable.path)
        #expect(ProtectedStoreOpener.probe(readable) == .posixError(EACCES))

        #expect(ProtectedStoreOpener.probe(missing) == .posixError(ENOENT))
        #expect(FolderAccessStatusMapper.map(ProtectedStoreOpener.probe(missing)) == .notSetUp)
    }

    @Test
    @MainActor
    func serviceChecksOnlyTheRequestedDatabaseAndDetectsLoss() throws {
        let home = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: home) }
        let messages = home.appending(path: "Library/Messages")
        try FileManager.default.createDirectory(at: messages, withIntermediateDirectories: true)
        let database = messages.appending(path: "chat.db")
        try Data().write(to: database)
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let service = FolderAccessService(home: home, defaults: defaults)
        #expect(service.currentStatus(for: .messages) == .granted)
        #expect(service.currentStatus(for: .notes) == .notSetUp)
        #expect(service.currentStatus(for: .attachments) == .notSetUp)
        try FileManager.default.createDirectory(at: messages.appending(path: "Attachments"),
                                                withIntermediateDirectories: false)
        #expect(service.currentStatus(for: .attachments) == .granted)
        // macOS may keep the path readable even after the picker bookmark is gone.
        service.forget(.attachments)
        #expect(service.currentStatus(for: .attachments) == .notGranted)
        let reopened = FolderAccessService(home: home, defaults: defaults)
        #expect(reopened.currentStatus(for: .attachments) == .notGranted)
        #expect(reopened.currentStatus(for: .messages) == .granted)
        try FileManager.default.removeItem(at: database)
        #expect(service.currentStatus(for: .messages) == .notSetUp)
    }
}
