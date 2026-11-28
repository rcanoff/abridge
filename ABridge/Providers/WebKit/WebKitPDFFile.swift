import Darwin
import Foundation

/// Writes exported PDFs: mode 0600, the parent directory must exist, never overwrites.
enum WebKitPDFFile {
    static func checkOutputPath(_ path: String) throws {
        var info = stat()
        if lstat(path, &info) == 0 {
            throw WebKitProviderError.outputExists("A file already exists at output_path; nothing was written")
        }
        let parent = (path as NSString).deletingLastPathComponent
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: parent, isDirectory: &isDirectory), isDirectory.boolValue else {
            throw WebKitProviderError.invalidArguments("The folder of output_path doesn't exist")
        }
    }

    /// Creates the file exclusively (`O_EXCL`, no symlink follow) and returns its size in bytes.
    static func writeExclusive(_ data: Data, to path: String) throws -> Int {
        let descriptor = path.withCString { open($0, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600) }
        guard descriptor >= 0 else {
            switch errno {
            case EEXIST:
                throw WebKitProviderError.outputExists("A file already exists at output_path; nothing was written")
            case ENOENT, ENOTDIR:
                throw WebKitProviderError.invalidArguments("The folder of output_path doesn't exist")
            default:
                throw WebKitProviderError.renderFailed(
                    "output_path could not be created (\(String(cString: strerror(errno))))"
                )
            }
        }
        defer { close(descriptor) }
        // The umask can only narrow 0600, but set it exactly anyway.
        _ = fchmod(descriptor, 0o600)

        let written = data.withUnsafeBytes { buffer -> Bool in
            guard var base = buffer.baseAddress else { return buffer.isEmpty }
            var remaining = buffer.count
            while remaining > 0 {
                let count = Darwin.write(descriptor, base, remaining)
                if count < 0 {
                    if errno == EINTR {
                        continue
                    }
                    return false
                }
                remaining -= count
                base += count
            }
            return true
        }
        guard written else {
            unlink(path)
            throw WebKitProviderError.renderFailed("Writing output_path failed; the partial file was removed")
        }
        return data.count
    }
}
