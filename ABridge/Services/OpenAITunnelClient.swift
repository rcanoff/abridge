import Foundation

/// One bundled client per running tunnel. The only file exchanged with it is a loopback health URL.
final class OpenAITunnelClient: Sendable {
    private let process: Process
    private let lifetime: FileHandle
    private let healthFile: URL
    private let session: URLSession

    private final class LocalOnly: NSObject, URLSessionTaskDelegate {
        func urlSession(
            _: URLSession, task _: URLSessionTask, willPerformHTTPRedirection _: HTTPURLResponse,
            newRequest _: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void
        ) {
            completionHandler(nil)
        }
    }

    private init(process: Process, lifetime: FileHandle, healthFile: URL) {
        self.process = process
        self.lifetime = lifetime
        self.healthFile = healthFile
        let config = URLSessionConfiguration.ephemeral
        config.connectionProxyDictionary = [:]
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForResource = 3
        session = URLSession(configuration: config, delegate: LocalOnly(), delegateQueue: nil)
    }

    static func launch(
        id: String, port: UInt16, lease: TunnelSession, vault: any BearerTokenPersisting,
        authorize: @MainActor @Sendable () throws -> Void
    ) async throws -> OpenAITunnelClient {
        guard let key = try? vault.loadBearerToken(), OpenAITunnel.validKey(key) else {
            throw TunnelSetupError.keychain
        }
        try Task.checkCancellation()
        let folder = FileManager.default.temporaryDirectory.appending(path: "ABridge-tunnel-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        let healthFile = folder.appending(path: "health")
        let child = Process()
        let lifetime = Pipe()
        child.executableURL = URL(fileURLWithPath: "/bin/sh")
        child.currentDirectoryURL = folder
        child.arguments = [
            "-c", Self.supervise, "abridge-tunnel",
            Bundle.main.bundleURL.appending(path: "Contents/Helpers/tunnel-client").path,
            "run", "--control-plane.tunnel-id", id, "--control-plane.api-key", "env:CONTROL_PLANE_API_KEY",
            "--control-plane.initial-poll-timeout", "2s", "--mcp.server-url", "http://127.0.0.1:\(port)/mcp",
            "--mcp.oauth-discovery", "disabled", "--mcp.extra-headers", "Authorization: env:ABRIDGE_LOCAL_BEARER",
            "--mcp.discovery-extra-headers", "Authorization: env:ABRIDGE_LOCAL_BEARER",
            "--health.listen-addr", "127.0.0.1:0", "--health.url-file", healthFile.path,
        ]
        // Do not inherit proxy, debug, endpoint overrides or credentials from the launching shell.
        child.environment = [
            "HOME": folder.path, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "CONTROL_PLANE_API_KEY": key,
            "ABRIDGE_LOCAL_BEARER": "Bearer " + lease.bearerToken(),
        ]
        child.standardInput = lifetime
        child.standardOutput = FileHandle.nullDevice
        child.standardError = FileHandle.nullDevice
        child.terminationHandler = { _ in try? FileManager.default.removeItem(at: folder) }
        do {
            // Keychain access can outlive a pause or a replacement. Serialize the final
            // ownership check and launch with the settings changes that revoke the lease.
            try await MainActor.run {
                try Task.checkCancellation()
                try authorize()
                try child.run()
            }
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        return OpenAITunnelClient(process: child, lifetime: lifetime.fileHandleForWriting, healthFile: healthFile)
    }

    /// macOS doesn't automatically stop a child on parent death. Only ABridge holds the
    /// pipe writer: EOF means it stopped the tunnel or crashed. Arguments are never evaluated as shell code.
    private static let supervise = """
    exec 3<&0
    "$@" </dev/null 3<&- &
    client=$!
    unset CONTROL_PLANE_API_KEY ABRIDGE_LOCAL_BEARER
    (read -r _ <&3; kill -TERM "$client" && sleep 2 && kill -KILL "$client") &
    watcher=$!
    wait "$client"
    kill "$watcher" 2>/dev/null
    """

    var isRunning: Bool {
        process.isRunning
    }

    func health() async throws -> TunnelHealth {
        let base = try String(contentsOf: healthFile, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        guard let parts = URLComponents(string: base), let port = parts.port, (1 ... 65535).contains(port),
              base == "http://127.0.0.1:\(port)", let url = URL(string: base + "/health?details=true")
        else { throw URLError(.badURL) }
        let (data, response) = try await session.data(from: url)
        guard (response as? HTTPURLResponse)?.url == url else { throw URLError(.badServerResponse) }
        return try JSONDecoder().decode(TunnelHealth.self, from: data)
    }

    func stop() {
        session.invalidateAndCancel()
        try? lifetime.close()
    }
}
