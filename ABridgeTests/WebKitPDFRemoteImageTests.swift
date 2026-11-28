@testable import ABridge
import Darwin
import Foundation
import Testing
import WebKit

/// A minimal HTTP/1.0 server on 127.0.0.1 that records each request path and answers every
/// request with a 1×1 PNG (or a small body for other paths).
private final class RecordingHTTPServer: @unchecked Sendable {
    let port: UInt16
    private let listener: Int32
    private let lock = NSLock()
    private var paths: [String] = []

    private static let png = Data(base64Encoded: [
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/",
        "iZk9HQAAAABJRU5ErkJggg==",
    ].joined()) ?? Data()

    init() throws {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw POSIXError(.EIO) }
        var reuse: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, listen(descriptor, 16) == 0 else {
            close(descriptor)
            throw POSIXError(.EADDRINUSE)
        }
        var boundAddress = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &boundAddress) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        listener = descriptor
        port = UInt16(bigEndian: boundAddress.sin_port)
        Thread.detachNewThread { [self] in serve() }
    }

    var requestedPaths: [String] {
        lock.withLock { paths }
    }

    func stop() {
        shutdown(listener, SHUT_RDWR)
        close(listener)
    }

    private func serve() {
        while true {
            let client = accept(listener, nil, nil)
            guard client >= 0 else { return }
            handle(client)
            close(client)
        }
    }

    private func handle(_ client: Int32) {
        var request = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while request.range(of: Data("\r\n\r\n".utf8)) == nil, request.count < 65536 {
            let count = read(client, &buffer, buffer.count)
            guard count > 0 else { break }
            request.append(contentsOf: buffer[0 ..< count])
        }
        let line = String(data: request.prefix { $0 != 13 }, encoding: .utf8) ?? ""
        let parts = line.split(separator: " ")
        let path = parts.count > 1 ? String(parts[1]) : "?"
        lock.withLock { paths.append(path) }

        let isImage = path.hasSuffix(".png")
        let body = isImage ? Self.png : Data("body { color: red }".utf8)
        let type = isImage ? "image/png" : "text/plain"
        var response = Data("HTTP/1.0 200 OK\r\nContent-Type: \(type)\r\nContent-Length: \(body.count)\r\n\r\n".utf8)
        response.append(body)
        response.withUnsafeBytes { _ = write(client, $0.baseAddress, $0.count) }
    }
}

@Suite("WebKit PDF remote images")
struct WebKitPDFRemoteImageTests {
    private func page(base: String) -> String {
        """
        <html><head>
        <meta charset="utf-8">
        <link rel="stylesheet" href="\(base)/style.css">
        <script src="\(base)/script.js"></script>
        <style>
        @font-face { font-family: Remote; src: url("\(base)/font.woff"); }
        body { font-family: Remote, sans-serif; }
        </style>
        </head><body>
        <p>Hello from Jordan Park.</p>
        <img src="\(base)/pixel.png" alt="">
        <iframe src="\(base)/frame.html"></iframe>
        <a href="\(base)/link">link</a>
        </body></html>
        """
    }

    /// Plain http images stay blocked even in remote-image mode, along with every other load.
    @Test
    func remoteImageModeRequestsNothingOverPlainHTTP() throws {
        let server = try RecordingHTTPServer()
        defer { server.stop() }
        let payload = try WebKitTestSupport.payload([
            "html": page(base: "http://127.0.0.1:\(server.port)"),
            "allow_remote_images": true,
        ])

        let response = WebKitProvider(renderer: LiveWebKitPDFRenderer())
            .handle(operation: "render_pdf", payloadJson: payload)

        #expect(response.ok, "render failed: \(response.errorJson ?? "")")
        #expect(server.requestedPaths.isEmpty, "unexpected loads: \(server.requestedPaths)")
    }

    /// A local https listener would need a certificate the system trusts, so the positive case is
    /// checked on the rule list itself: its only exception beyond `about:`/`data:` is `https`
    /// images, after a block-everything rule, and both lists compile in WebKit.
    @Test
    @MainActor
    func remoteImageRulesAllowOnlyHTTPSImages() async throws {
        let rules = try #require(
            JSONSerialization.jsonObject(with: Data(WebKitPDFRenderJob.remoteImageRules.utf8)) as? [[String: Any]]
        )
        let exceptions = rules
            .filter { ($0["action"] as? [String: Any])?["type"] as? String == "ignore-previous-rules" }
        let filters = exceptions.compactMap { ($0["trigger"] as? [String: Any])?["url-filter"] as? String }
        #expect(filters == ["^about:", "^data:", "^https://"])
        let imageTrigger = try #require(exceptions.last?["trigger"] as? [String: Any])
        #expect(imageTrigger["resource-type"] as? [String] == ["image"])
        let first = try #require(rules.first?["action"] as? [String: Any])
        #expect(first["type"] as? String == "block")
        let last = try #require(rules.last?["action"] as? [String: Any])
        #expect(last["type"] as? String == "block-cookies")

        for (identifier, source) in [
            ("abridge-tests-remote-images", WebKitPDFRenderJob.remoteImageRules),
            ("abridge-tests-block-network", WebKitPDFRenderJob.blockingRules),
        ] {
            let compiled = try await WKContentRuleListStore.default()
                .compileContentRuleList(forIdentifier: identifier, encodedContentRuleList: source)
            #expect(compiled != nil)
            try await WKContentRuleListStore.default().removeContentRuleList(forIdentifier: identifier)
        }
    }

    @Test
    func defaultModeFetchesNothingFromTheSameServer() throws {
        let server = try RecordingHTTPServer()
        defer { server.stop() }
        let payload = try WebKitTestSupport.payload(["html": page(base: "http://127.0.0.1:\(server.port)")])

        let response = WebKitProvider(renderer: LiveWebKitPDFRenderer())
            .handle(operation: "render_pdf", payloadJson: payload)

        #expect(response.ok, "render failed: \(response.errorJson ?? "")")
        #expect(server.requestedPaths.isEmpty)
    }
}
