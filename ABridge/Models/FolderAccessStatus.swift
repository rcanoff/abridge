import Foundation

enum AppFolder: String, CaseIterable {
    case messages, attachments, notes

    var title: String {
        switch self {
        case .messages: "Messages folder"
        case .attachments: "Messages attachments"
        case .notes: "Notes folder"
        }
    }

    var path: String {
        switch self {
        case .messages: "Library/Messages"
        case .attachments: "Library/Messages/Attachments"
        case .notes: "Library/Group Containers/group.com.apple.notes"
        }
    }

    func directory(in home: URL) -> URL {
        home.appending(path: path, directoryHint: .isDirectory)
    }

    func matches(_ url: URL, in home: URL) -> Bool {
        url.isFileURL && url.standardizedFileURL.path == directory(in: home).standardizedFileURL.path
    }

    func resource(in home: URL) -> URL {
        let folder = directory(in: home)
        switch self {
        case .messages: return folder.appending(path: "chat.db", directoryHint: .notDirectory)
        case .attachments: return folder
        case .notes: return folder.appending(path: "NoteStore.sqlite", directoryHint: .notDirectory)
        }
    }

    var setupHint: String {
        switch self {
        case .messages: "Open Messages and sign in on this Mac first."
        case .attachments: "Download an attachment in Messages first."
        case .notes: "Open Notes on this Mac first."
        }
    }
}

enum FolderAccessStatus: Equatable {
    case granted
    case notGranted
    case notSetUp
    case unknown

    var grantsAccess: Bool {
        self == .granted
    }
}

enum ProtectedStoreProbeOutcome: Equatable {
    case opened
    case posixError(Int32)
}

enum FolderAccessStatusMapper {
    static func map(_ outcome: ProtectedStoreProbeOutcome) -> FolderAccessStatus {
        switch outcome {
        case .opened:
            .granted
        case let .posixError(code) where code == ENOENT:
            .notSetUp
        case let .posixError(code) where code == EPERM || code == EACCES:
            .notGranted
        case .posixError:
            .unknown
        }
    }
}
