import Foundation

enum ProtectedStoreLocation {
    /// Notes' Core Data store. TCC hides this file until the app has Full Disk Access.
    static var noteStoreSQLite: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appending(
                path: "Library/Group Containers/group.com.apple.notes/NoteStore.sqlite",
                directoryHint: .notDirectory
            )
    }

    /// Messages' database. TCC hides this file until the app has Full Disk Access.
    static var messagesChatDB: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appending(path: "Library/Messages/chat.db", directoryHint: .notDirectory)
    }

    /// The stores ABridge reads. Any one of them that exists answers for the system-wide grant.
    static var all: [URL] {
        [noteStoreSQLite, messagesChatDB]
    }
}

enum ProtectedStoreOpener {
    /// `FileManager.isReadableFile` is not enough under TCC. Opening read-only is the probe.
    static func probe(_ url: URL) -> ProtectedStoreProbeOutcome {
        url.withUnsafeFileSystemRepresentation { path in
            guard let path else { return .posixError(ENOENT) }
            let fileDescriptor = open(path, O_RDONLY)
            if fileDescriptor >= 0 {
                close(fileDescriptor)
                return .opened
            }
            return .posixError(errno)
        }
    }
}

@MainActor
final class FullDiskAccessService: FullDiskAccessChecking {
    private let storeURLs: [URL]
    private let probe: (URL) -> ProtectedStoreProbeOutcome

    init(
        storeURLs: [URL] = ProtectedStoreLocation.all,
        probe: @escaping (URL) -> ProtectedStoreProbeOutcome = ProtectedStoreOpener.probe
    ) {
        self.storeURLs = storeURLs
        self.probe = probe
    }

    func currentStatus() -> FullDiskAccessStatus {
        FullDiskAccessStatusMapper.map(storeURLs.map(probe))
    }
}
