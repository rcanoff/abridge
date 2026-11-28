@testable import ABridge
import Foundation
import PDFKit
import Testing

private final class StubPDFRenderer: WebKitPDFRendering, @unchecked Sendable {
    private let lock = NSLock()
    private var options: [WebKitRenderOptions] = []
    let result: Result<Data, WebKitProviderError>

    init(result: Result<Data, WebKitProviderError>) {
        self.result = result
    }

    var receivedOptions: [WebKitRenderOptions] {
        lock.withLock { options }
    }

    func renderPDF(html _: String, options: WebKitRenderOptions) throws -> Data {
        lock.withLock { self.options.append(options) }
        return try result.get()
    }
}

/// PDFs and temporary folders for the webkit tests.
enum WebKitTestSupport {
    static func pdf(pages: Int) -> Data {
        let document = PDFDocument()
        for index in 0 ..< pages {
            document.insert(PDFPage(), at: index)
        }
        return document.dataRepresentation() ?? Data()
    }

    static func temporaryDirectory() throws -> URL {
        let directory = FileManager.default.temporaryDirectory
            .appending(path: "ABridgeTests-webkit-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }

    static func payload(_ object: [String: Any]) throws -> String {
        try #require(String(data: JSONSerialization.data(withJSONObject: object), encoding: .utf8))
    }

    static func object(_ response: ProviderResponse) throws -> [String: Any] {
        try #require(JSONSerialization.jsonObject(with: Data(response.payloadJson.utf8)) as? [String: Any])
    }

    static func errorCode(_ response: ProviderResponse) throws -> String? {
        let json = try #require(response.errorJson)
        let object = try JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any]
        return object?["code"] as? String
    }
}

@Suite("WebKit provider")
struct WebKitProviderTests {
    private let html = #"{"html": "<p>Hi</p>"}"#

    @Test(arguments: [
        "not json",
        "[]",
        #"{"html": 3}"#,
        #"{"html": ""}"#,
        "{}",
        #"{"html": "<p>Hi</p>", "allow_remote_images": "yes"}"#,
        #"{"html": "<p>Hi</p>", "output_path": "relative.pdf"}"#,
    ])
    func invalidPayloadsAreInvalidArguments(payload: String) throws {
        let provider = WebKitProvider(renderer: StubPDFRenderer(result: .success(WebKitTestSupport.pdf(pages: 1))))

        let response = provider.handle(operation: "render_pdf", payloadJson: payload)

        #expect(!response.ok)
        #expect(try WebKitTestSupport.errorCode(response) == "invalid_arguments")
    }

    @Test
    func unknownOperationIsReported() throws {
        let provider = WebKitProvider(renderer: StubPDFRenderer(result: .success(Data())))

        let response = provider.handle(operation: "screenshot", payloadJson: "{}")

        #expect(try WebKitTestSupport.errorCode(response) == "unknown_operation")
    }

    @Test
    func rendererErrorsMapToCodes() throws {
        let failing = WebKitProvider(renderer: StubPDFRenderer(result: .failure(.renderFailed("nope"))))
        let slow = WebKitProvider(renderer: StubPDFRenderer(result: .failure(.timedOut)))
        let notPDF = WebKitProvider(renderer: StubPDFRenderer(result: .success(Data("%PDF garbage".utf8))))

        #expect(try WebKitTestSupport.errorCode(failing.handle(operation: "render_pdf", payloadJson: html))
            == "render_failed")
        #expect(try WebKitTestSupport.errorCode(slow.handle(operation: "render_pdf", payloadJson: html))
            == "render_timeout")
        #expect(try WebKitTestSupport.errorCode(notPDF.handle(operation: "render_pdf", payloadJson: html))
            == "render_failed")
    }

    @Test
    func successReturnsBase64PDFDataAndPageCount() throws {
        let bytes = WebKitTestSupport.pdf(pages: 3)
        let renderer = StubPDFRenderer(result: .success(bytes))
        let provider = WebKitProvider(renderer: renderer)

        let response = provider.handle(operation: "render_pdf", payloadJson: html)

        #expect(response.ok)
        let object = try WebKitTestSupport.object(response)
        #expect(try Data(base64Encoded: #require(object["pdf_data"] as? String)) == bytes)
        #expect(object["page_count"] as? Int == 3)
        let expected = WebKitRenderOptions(
            allowRemoteImages: false,
            timeout: WebKitProvider.renderTimeout(htmlBytes: "<p>Hi</p>".utf8.count)
        )
        #expect(renderer.receivedOptions == [expected])
    }

    @Test
    func allowRemoteImagesIsPassedToTheRenderer() {
        let renderer = StubPDFRenderer(result: .success(WebKitTestSupport.pdf(pages: 1)))

        _ = WebKitProvider(renderer: renderer).handle(
            operation: "render_pdf",
            payloadJson: #"{"html": "<p>Hi</p>", "allow_remote_images": true}"#
        )

        #expect(renderer.receivedOptions.first?.allowRemoteImages == true)
    }

    @Test
    func timeoutScalesWithSizeUpToFiveMinutes() {
        #expect(WebKitProvider.renderTimeout(htmlBytes: 0) == 30)
        #expect(WebKitProvider.renderTimeout(htmlBytes: 10 * 1_048_576) == 80)
        #expect(WebKitProvider.renderTimeout(htmlBytes: 64 * 1_048_576) == 300)
    }

    @Test
    func outputPathWritesAPrivateFileAndReportsItsSize() throws {
        let directory = try WebKitTestSupport.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let path = directory.appending(path: "export.pdf").path(percentEncoded: false)
        let bytes = WebKitTestSupport.pdf(pages: 2)
        let provider = WebKitProvider(renderer: StubPDFRenderer(result: .success(bytes)))

        let response = try provider.handle(
            operation: "render_pdf",
            payloadJson: WebKitTestSupport.payload(["html": "<p>Hi</p>", "output_path": path])
        )

        #expect(response.ok, "\(response.errorJson ?? "")")
        let object = try WebKitTestSupport.object(response)
        #expect(object["file_path"] as? String == path)
        #expect(object["page_count"] as? Int == 2)
        #expect(object["file_size"] as? Int == bytes.count)
        #expect(object["pdf_data"] == nil)
        #expect(try Data(contentsOf: URL(fileURLWithPath: path)) == bytes)
        let mode = try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int
        #expect(mode == 0o600)
    }

    @Test
    func outputPathRefusesAnExistingFileAndAMissingFolder() throws {
        let directory = try WebKitTestSupport.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let existing = directory.appending(path: "existing.pdf")
        try Data("keep".utf8).write(to: existing)
        let missing = directory.appending(path: "missing/export.pdf")
        let renderer = StubPDFRenderer(result: .success(WebKitTestSupport.pdf(pages: 1)))
        let provider = WebKitProvider(renderer: renderer)

        let exists = try provider.handle(
            operation: "render_pdf",
            payloadJson: WebKitTestSupport.payload([
                "html": "<p>Hi</p>", "output_path": existing.path(percentEncoded: false),
            ])
        )
        let noFolder = try provider.handle(
            operation: "render_pdf",
            payloadJson: WebKitTestSupport.payload([
                "html": "<p>Hi</p>", "output_path": missing.path(percentEncoded: false),
            ])
        )

        #expect(try WebKitTestSupport.errorCode(exists) == "output_exists")
        #expect(try Data(contentsOf: existing) == Data("keep".utf8))
        #expect(try WebKitTestSupport.errorCode(noFolder) == "invalid_arguments")
        #expect(renderer.receivedOptions.isEmpty)
    }

    @Test
    func bridgeRoutesWebKitProvider() {
        let bridge = AppleProviderBridge(webKitProvider: WebKitProvider(renderer: StubPDFRenderer(
            result: .success(WebKitTestSupport.pdf(pages: 1))
        )))

        let response = bridge.callProvider(request: ProviderRequest(
            provider: "webkit",
            operation: "render_pdf",
            payloadJson: html
        ))

        #expect(response.ok)
    }

    /// Runs off the main actor, as Rust's calls do, so the main run loop stays free for WebKit.
    @Test
    func liveRendererPaginatesLongHTMLIntoLetterPages() throws {
        let paragraphs = (1 ... 200)
            .map { "<p>Paragraph \($0) from Jordan Park, long enough to wrap across the page width.</p>" }
            .joined()
        let html = """
        <html><head><meta charset="utf-8"></head><body>
        <img src="https://example.com/tracker.png" alt="">
        <h1>Hello</h1>\(paragraphs)
        </body></html>
        """
        let provider = WebKitProvider(renderer: LiveWebKitPDFRenderer())

        let payload = try WebKitTestSupport.payload(["html": html])
        let response = provider.handle(operation: "render_pdf", payloadJson: payload)

        #expect(response.ok, "render failed: \(response.errorJson ?? "")")
        let object = try WebKitTestSupport.object(response)
        let data = try #require((object["pdf_data"] as? String).flatMap { Data(base64Encoded: $0) })
        #expect(data.starts(with: Data("%PDF".utf8)))
        let document = try #require(PDFDocument(data: data))
        #expect(document.pageCount > 1)
        #expect(object["page_count"] as? Int == document.pageCount)
        let bounds = try #require(document.page(at: 0)).bounds(for: .mediaBox)
        #expect(bounds.width == 612)
        #expect(bounds.height == 792)
    }

    /// A few hundred pages must finish inside the size-scaled timeout (here well under a minute).
    @Test
    func liveRendererHandlesAVeryLongDocument() throws {
        let messages = (1 ... 1000).map { number in
            "<h2>Message \(number) from Jordan Park</h2>"
                + (1 ... 12).map { "<p>Line \($0) of message \(number), written to fill the page.</p>" }.joined()
        }.joined()
        let html = "<html><head><meta charset=\"utf-8\"></head><body>\(messages)</body></html>"
        let timeout = WebKitProvider.renderTimeout(htmlBytes: html.utf8.count)
        let started = Date()

        let response = try WebKitProvider(renderer: LiveWebKitPDFRenderer())
            .handle(operation: "render_pdf", payloadJson: WebKitTestSupport.payload(["html": html]))

        #expect(response.ok, "render failed: \(response.errorJson ?? "")")
        #expect(Date().timeIntervalSince(started) < timeout)
        let pages = try #require(WebKitTestSupport.object(response)["page_count"] as? Int)
        #expect(pages >= 200)
    }
}

@Suite("WebKit merge_pdfs")
struct WebKitMergePDFsTests {
    private let provider = WebKitProvider(renderer: StubPDFRenderer(result: .success(Data())))

    @Test
    func mergedPageCountsAddUp() throws {
        let directory = try WebKitTestSupport.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        var inputs: [String] = []
        for (index, pages) in [2, 3, 1].enumerated() {
            let url = directory.appending(path: "part\(index).pdf")
            try WebKitTestSupport.pdf(pages: pages).write(to: url)
            inputs.append(url.path(percentEncoded: false))
        }
        let output = directory.appending(path: "merged.pdf").path(percentEncoded: false)

        let response = try provider.handle(
            operation: "merge_pdfs",
            payloadJson: WebKitTestSupport.payload(["pdf_paths": inputs, "output_path": output])
        )

        #expect(response.ok, "\(response.errorJson ?? "")")
        let object = try WebKitTestSupport.object(response)
        #expect(object["page_count"] as? Int == 6)
        #expect(object["file_path"] as? String == output)
        let size = try #require(object["file_size"] as? Int)
        #expect(try FileManager.default.attributesOfItem(atPath: output)[.size] as? Int == size)
        #expect(PDFDocument(url: URL(fileURLWithPath: output))?.pageCount == 6)
        #expect(try FileManager.default.attributesOfItem(atPath: output)[.posixPermissions] as? Int == 0o600)
    }

    @Test
    func refusesAnExistingOutput() throws {
        let directory = try WebKitTestSupport.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let input = directory.appending(path: "part.pdf")
        try WebKitTestSupport.pdf(pages: 1).write(to: input)

        let response = try provider.handle(
            operation: "merge_pdfs",
            payloadJson: WebKitTestSupport.payload([
                "pdf_paths": [input.path(percentEncoded: false)],
                "output_path": input.path(percentEncoded: false),
            ])
        )

        #expect(try WebKitTestSupport.errorCode(response) == "output_exists")
    }

    @Test
    func reportsABadInputWithoutWritingOutput() throws {
        let directory = try WebKitTestSupport.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let good = directory.appending(path: "good.pdf")
        try WebKitTestSupport.pdf(pages: 1).write(to: good)
        let bad = directory.appending(path: "bad.pdf")
        try Data("not a pdf".utf8).write(to: bad)
        let output = directory.appending(path: "merged.pdf").path(percentEncoded: false)

        let response = try provider.handle(
            operation: "merge_pdfs",
            payloadJson: WebKitTestSupport.payload([
                "pdf_paths": [good.path(percentEncoded: false), bad.path(percentEncoded: false)],
                "output_path": output,
            ])
        )

        #expect(try WebKitTestSupport.errorCode(response) == "merge_failed")
        let message = try #require(response.errorJson)
        #expect(message.contains("pdf_paths[1]"))
        #expect(!FileManager.default.fileExists(atPath: output))
    }

    @Test(arguments: [
        "{}",
        #"{"pdf_paths": [], "output_path": "/tmp/x.pdf"}"#,
        #"{"pdf_paths": ["relative.pdf"], "output_path": "/tmp/x.pdf"}"#,
        #"{"pdf_paths": ["/tmp/a.pdf"]}"#,
    ])
    func invalidPayloadsAreInvalidArguments(payload: String) throws {
        let response = provider.handle(operation: "merge_pdfs", payloadJson: payload)

        #expect(try WebKitTestSupport.errorCode(response) == "invalid_arguments")
    }
}
