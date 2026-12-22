import AppKit
import Foundation

enum ProtectedStoreOpener {
    /// `FileManager.isReadableFile` is not enough under TCC. Opening read-only is the probe.
    static func probe(_ url: URL) -> ProtectedStoreProbeOutcome {
        url.withUnsafeFileSystemRepresentation { path in
            guard let path else { return .posixError(ENOENT) }
            let flags = O_RDONLY | O_CLOEXEC | O_NOFOLLOW | (url.hasDirectoryPath ? O_DIRECTORY : 0)
            let fileDescriptor = open(path, flags)
            if fileDescriptor >= 0 {
                close(fileDescriptor)
                return .opened
            }
            return .posixError(errno)
        }
    }
}

@MainActor
final class FolderAccessService: FolderAccessChecking {
    private let home: URL
    private let defaults: UserDefaults
    private var scopes: [AppFolder: FolderScope] = [:]

    init(home: URL = FileManager.default.homeDirectoryForCurrentUser, defaults: UserDefaults = .standard) {
        self.home = home
        self.defaults = defaults
    }

    func currentStatus(for folder: AppFolder) -> FolderAccessStatus {
        if scopes[folder] == nil {
            guard !defaults.bool(forKey: "folderAccess.blocked.\(folder.rawValue)") else { return .notGranted }
            restore(folder)
        }
        // A system grant can also allow this resource without a bookmark. Never infer another grant.
        let result = ProtectedStoreOpener.probe(folder.resource(in: home))
        let status = FolderAccessStatusMapper.map(result)
        if !status.grantsAccess { scopes[folder] = nil }
        return status
    }

    func forget(_ folder: AppFolder) {
        // macOS may still allow the path after the bookmark is deleted, even after relaunch.
        defaults.set(true, forKey: "folderAccess.blocked.\(folder.rawValue)")
        defaults.removeObject(forKey: "folderAccess.\(folder.rawValue)")
        scopes[folder] = nil
    }

    func suspend() {
        scopes.removeAll()
    }

    func requestAccess(to folder: AppFolder) async throws {
        let panel = NSOpenPanel()
        let selection = FolderSelection(folder: folder, home: home)
        panel.delegate = selection
        panel.title = folder.title
        panel.message = "Select ~/\(folder.path) to allow access to this folder only."
        panel.prompt = "Allow"
        panel.directoryURL = folder.directory(in: home)
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = false
        panel.allowsMultipleSelection = false
        guard await panel.begin() == .OK, let url = panel.url else { return }
        let scope = FolderScope(url)
        try selection.validate(url)
        let result = ProtectedStoreOpener.probe(folder.resource(in: home))
        guard result == .opened else {
            let reason = result == .posixError(ENOENT) ? folder.setupHint :
                "macOS still blocks this folder. Check Files & Folders in Privacy & Security."
            throw FolderAccessError(message: "\(folder.title): \(reason)")
        }
        try remember(url, for: folder)
        defaults.removeObject(forKey: "folderAccess.blocked.\(folder.rawValue)")
        scopes[folder] = scope
    }

    private func remember(_ url: URL, for folder: AppFolder) throws {
        var options: URL.BookmarkCreationOptions = [.withSecurityScope]
        if folder != .attachments { options.insert(.securityScopeAllowOnlyReadAccess) }
        let data = try url.bookmarkData(options: options, includingResourceValuesForKeys: nil, relativeTo: nil)
        defaults.set(data, forKey: "folderAccess.\(folder.rawValue)")
    }

    private func restore(_ folder: AppFolder) {
        let key = "folderAccess.\(folder.rawValue)"
        guard let data = defaults.data(forKey: key) else { return }
        var stale = false
        let options: URL.BookmarkResolutionOptions = [.withSecurityScope, .withoutUI, .withoutMounting]
        guard let url = try? URL(resolvingBookmarkData: data, options: options, relativeTo: nil,
                                 bookmarkDataIsStale: &stale),
            folder.matches(url, in: home), url.startAccessingSecurityScopedResource()
        else {
            defaults.removeObject(forKey: key)
            return
        }
        scopes[folder] = FolderScope(url)
        if stale { try? remember(url, for: folder) }
    }
}

/// The panel starts access implicitly; restored bookmarks start it explicitly.
private final class FolderScope {
    private let url: URL

    init(_ url: URL) {
        self.url = url
    }

    deinit {
        url.stopAccessingSecurityScopedResource()
    }
}

private struct FolderAccessError: LocalizedError {
    let message: String
    var errorDescription: String? {
        message
    }
}

@MainActor
private final class FolderSelection: NSObject, NSOpenSavePanelDelegate {
    let folder: AppFolder
    let home: URL

    init(folder: AppFolder, home: URL) {
        self.folder = folder
        self.home = home
    }

    func panel(_: Any, validate url: URL) throws {
        try validate(url)
    }

    func validate(_ url: URL) throws {
        guard folder.matches(url, in: home) else {
            throw FolderAccessError(message: "Choose only ~/\(folder.path), not a different folder.")
        }
    }
}
