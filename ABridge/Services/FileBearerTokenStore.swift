import Darwin
import Foundation

struct FileBearerTokenError: Error, Equatable {
    let message: String
}

struct FileBearerTokenStore: BearerTokenPersisting {
    private let fileURL: URL

    init(fileURL: URL? = nil) {
        self.fileURL = fileURL ?? Self.defaultFileURL()
    }

    static func defaultFileURL(bundleIdentifier: String? = Bundle.main.bundleIdentifier) -> URL {
        let appSupport = URL.applicationSupportDirectory
        let folder = bundleIdentifier == "io.github.rcanoff.ABridge.debug" ? "ABridge Debug" : "ABridge"
        return appSupport
            .appendingPathComponent(folder, isDirectory: true)
            .appendingPathComponent("api-key", isDirectory: false)
    }

    var fileURLForTesting: URL {
        fileURL
    }

    func loadBearerToken() throws -> String? {
        let descriptor = open(fileURL.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard descriptor >= 0 else {
            if errno == ENOENT { return nil }
            throw FileBearerTokenError(message: "could not open credential file")
        }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? file.close() }
        var attributes = stat()
        guard fstat(descriptor, &attributes) == 0, attributes.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
              let data = try file.readToEnd(),
              let token = String(data: data, encoding: .utf8), !token.isEmpty
        else {
            throw FileBearerTokenError(message: "invalid token data in file")
        }
        return token
    }

    func saveBearerToken(_ token: String) throws {
        let directory = fileURL.deletingLastPathComponent()
        try FileManager.default.createDirectory(
            at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
        )
        // Create the replacement private from the first byte; chmod after publishing leaves an exposure window.
        let temporary = directory.appending(path: UUID().uuidString)
        let descriptor = open(temporary.path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
        guard descriptor >= 0 else { throw FileBearerTokenError(message: "could not create credential file") }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        do {
            try file.write(contentsOf: Data(token.utf8))
            try file.close()
            guard rename(temporary.path, fileURL.path) == 0 else {
                throw FileBearerTokenError(message: "could not replace credential file")
            }
        } catch {
            try? FileManager.default.removeItem(at: temporary)
            throw error
        }
    }

    func deleteBearerToken() throws {
        guard unlink(fileURL.path) == 0 || errno == ENOENT else {
            throw FileBearerTokenError(message: "could not delete credential file")
        }
    }
}
