@testable import ABridge
import Darwin
import Foundation
import Testing

/// A TCP listener on 127.0.0.1 that records whether anything connected. The kernel completes
/// handshakes into the backlog even when nobody calls `accept`, so a non-blocking `accept`
/// afterwards sees every connection attempt that reached the port.
private final class LoopbackListener {
    let port: UInt16
    private let socketDescriptor: Int32

    init() throws {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw POSIXError(.EIO) }
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        address.sin_port = 0
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, listen(descriptor, 16) == 0 else {
            close(descriptor)
            throw POSIXError(.EADDRINUSE)
        }
        _ = fcntl(descriptor, F_SETFL, fcntl(descriptor, F_GETFL) | O_NONBLOCK)

        var boundAddress = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &boundAddress) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        socketDescriptor = descriptor
        port = UInt16(bigEndian: boundAddress.sin_port)
    }

    deinit {
        close(socketDescriptor)
    }

    func acceptedAnyConnection() -> Bool {
        let client = accept(socketDescriptor, nil, nil)
        guard client >= 0 else { return false }
        close(client)
        return true
    }
}

@Suite("WebKit PDF network isolation")
struct WebKitPDFNetworkIsolationTests {
    /// Runs off the main actor, as Rust's calls do, so the main run loop stays free for WebKit.
    @Test
    func renderNeverConnectsToReferencedHosts() throws {
        let listener = try LoopbackListener()
        let base = "http://127.0.0.1:\(listener.port)"
        let html = """
        <html><head>
        <meta charset="utf-8">
        <link rel="stylesheet" href="\(base)/style.css">
        </head><body>
        <p>Hello from Jordan Park.</p>
        <img src="\(base)/pixel.png" alt="">
        <iframe src="\(base)/frame.html"></iframe>
        <a href="\(base)/link">link</a>
        </body></html>
        """
        let payload = try #require(
            String(data: JSONSerialization.data(withJSONObject: ["html": html]), encoding: .utf8)
        )

        let response = WebKitProvider(renderer: LiveWebKitPDFRenderer())
            .handle(operation: "render_pdf", payloadJson: payload)

        #expect(!listener.acceptedAnyConnection(), "WebKit connected to the loopback listener")
        #expect(response.ok, "render failed: \(response.errorJson ?? "")")
        let object = try JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8)) as? [String: Any]
        let data = try #require((object?["pdf_data"] as? String).flatMap { Data(base64Encoded: $0) })
        #expect(data.starts(with: Data("%PDF".utf8)))
    }
}
