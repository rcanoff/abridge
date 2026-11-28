import Foundation
import PDFKit

enum WebKitProviderError: Error, Equatable {
    case invalidArguments(String)
    case renderFailed(String)
    case timedOut
    case outputExists(String)
    case mergeFailed(String)
}

extension WebKitProviderError: MainQueueCallbackWaitFailure {
    static func callbackWaitFailed(_ message: String) -> Self {
        .renderFailed(message)
    }
}

/// How one page is rendered.
struct WebKitRenderOptions: Equatable {
    /// Permits `https` image loads (img and CSS background images) and nothing else.
    var allowRemoteImages = false
    var timeout: TimeInterval = WebKitProvider.renderTimeout(htmlBytes: 0)
}

/// Renders a self-contained HTML page into PDF bytes.
protocol WebKitPDFRendering: Sendable {
    func renderPDF(html: String, options: WebKitRenderOptions) throws -> Data
}

enum LiveWebKitEnvironment {
    static let sharedProvider = WebKitProvider(renderer: LiveWebKitPDFRenderer())
}

/// Bridge provider `webkit`. Rust's mail export sends a sanitized page; WebKit renders it with
/// JavaScript off and, unless remote images are allowed, every network load blocked.
/// Not `@MainActor`: Rust calls this from background threads, and WebKit needs the main run loop
/// free while the renderer waits.
struct WebKitProvider: Sendable {
    /// Rust bounds the page well below this; the cap guards direct calls.
    static let maxHTMLBytes = 64 * 1024 * 1024
    static let maxMergeInputs = 1000

    let renderer: any WebKitPDFRendering

    /// 30 s plus 5 s per MiB of HTML, at most 5 minutes, so pages of several hundred emails finish.
    static func renderTimeout(htmlBytes: Int) -> TimeInterval {
        min(300, 30 + Double(htmlBytes) / 1_048_576 * 5)
    }

    func handle(operation: String, payloadJson: String) -> ProviderResponse {
        do {
            switch operation {
            case "render_pdf":
                return try success(renderPDF(payloadJson: payloadJson))
            case "merge_pdfs":
                return try success(mergePDFs(payloadJson: payloadJson))
            default:
                return errorResponse(code: "unknown_operation", message: "Unknown webkit operation: \(operation)")
            }
        } catch let error as WebKitProviderError {
            return errorResponse(for: error)
        } catch {
            return errorResponse(code: "render_failed", message: "Failed to encode the response")
        }
    }

    /// `{html, allow_remote_images?, output_path?}` → `{pdf_data, page_count}` or
    /// `{file_path, page_count, file_size}` when `output_path` is given.
    private func renderPDF(payloadJson: String) throws -> [String: Any] {
        let arguments = try object(from: payloadJson)
        let html = try htmlArgument(in: arguments)
        let allowRemoteImages = try optionalBool(arguments, "allow_remote_images") ?? false
        let outputPath = try optionalOutputPath(in: arguments)

        let pdf = try renderer.renderPDF(
            html: html,
            options: WebKitRenderOptions(
                allowRemoteImages: allowRemoteImages,
                timeout: Self.renderTimeout(htmlBytes: html.utf8.count)
            )
        )
        guard let document = PDFDocument(data: pdf) else {
            throw WebKitProviderError.renderFailed("WebKit did not produce a readable PDF")
        }
        guard let outputPath else {
            return ["pdf_data": pdf.base64EncodedString(), "page_count": document.pageCount]
        }
        let size = try WebKitPDFFile.writeExclusive(pdf, to: outputPath)
        return ["file_path": outputPath, "page_count": document.pageCount, "file_size": size]
    }

    /// `{pdf_paths, output_path}` → `{file_path, page_count, file_size}`.
    private func mergePDFs(payloadJson: String) throws -> [String: Any] {
        let arguments = try object(from: payloadJson)
        guard let paths = arguments["pdf_paths"] as? [String], !paths.isEmpty else {
            throw WebKitProviderError.invalidArguments("pdf_paths must be a non-empty array of absolute paths")
        }
        guard paths.count <= Self.maxMergeInputs else {
            throw WebKitProviderError.invalidArguments("pdf_paths can hold at most \(Self.maxMergeInputs) files")
        }
        for (index, path) in paths.enumerated() where !path.hasPrefix("/") {
            throw WebKitProviderError.invalidArguments("pdf_paths[\(index)] must be an absolute path")
        }
        guard let outputPath = try optionalOutputPath(in: arguments) else {
            throw WebKitProviderError.invalidArguments("output_path must be an absolute path")
        }

        let merged = PDFDocument()
        for (index, path) in paths.enumerated() {
            guard let input = PDFDocument(url: URL(fileURLWithPath: path)) else {
                throw WebKitProviderError.mergeFailed("pdf_paths[\(index)] is not a readable PDF: \(path)")
            }
            guard !input.isLocked else {
                throw WebKitProviderError.mergeFailed("pdf_paths[\(index)] is password protected: \(path)")
            }
            for pageIndex in 0 ..< input.pageCount {
                guard let page = input.page(at: pageIndex)?.copy() as? PDFPage else {
                    throw WebKitProviderError.mergeFailed("pdf_paths[\(index)] page \(pageIndex + 1) can't be read")
                }
                merged.insert(page, at: merged.pageCount)
            }
        }
        guard let data = merged.dataRepresentation() else {
            throw WebKitProviderError.mergeFailed("The merged PDF could not be written")
        }
        let size = try WebKitPDFFile.writeExclusive(data, to: outputPath)
        return ["file_path": outputPath, "page_count": merged.pageCount, "file_size": size]
    }

    private func object(from payloadJson: String) throws -> [String: Any] {
        guard let object = try? JSONSerialization.jsonObject(with: Data(payloadJson.utf8)),
              let dictionary = object as? [String: Any]
        else {
            throw WebKitProviderError.invalidArguments("Arguments must be a JSON object")
        }
        return dictionary
    }

    func htmlArgument(from payloadJson: String) throws -> String {
        try htmlArgument(in: object(from: payloadJson))
    }

    private func htmlArgument(in dictionary: [String: Any]) throws -> String {
        guard let html = dictionary["html"] as? String else {
            throw WebKitProviderError.invalidArguments("html must be a string")
        }
        guard !html.isEmpty else {
            throw WebKitProviderError.invalidArguments("html must not be empty")
        }
        guard html.utf8.count <= Self.maxHTMLBytes else {
            throw WebKitProviderError.invalidArguments("html is larger than 64 MiB")
        }
        return html
    }

    private func optionalBool(_ dictionary: [String: Any], _ key: String) throws -> Bool? {
        guard let value = dictionary[key], !(value is NSNull) else { return nil }
        guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else {
            throw WebKitProviderError.invalidArguments("\(key) must be true or false")
        }
        return number.boolValue
    }

    /// Checked before any work so a bad path fails fast; the write itself refuses an existing file again.
    private func optionalOutputPath(in dictionary: [String: Any]) throws -> String? {
        guard let value = dictionary["output_path"], !(value is NSNull) else { return nil }
        guard let path = value as? String, path.hasPrefix("/") else {
            throw WebKitProviderError.invalidArguments("output_path must be an absolute path")
        }
        try WebKitPDFFile.checkOutputPath(path)
        return path
    }

    private func success(_ payload: [String: Any]) throws -> ProviderResponse {
        let data = try JSONSerialization.data(withJSONObject: payload)
        guard let json = String(data: data, encoding: .utf8) else {
            throw WebKitProviderError.renderFailed("Failed to encode the response")
        }
        return ProviderResponse(ok: true, payloadJson: json, errorJson: nil)
    }

    func errorResponse(for error: WebKitProviderError) -> ProviderResponse {
        switch error {
        case let .invalidArguments(message):
            errorResponse(code: "invalid_arguments", message: message)
        case let .renderFailed(message):
            errorResponse(code: "render_failed", message: message)
        case .timedOut:
            errorResponse(code: "render_timeout", message: "Rendering the PDF took too long")
        case let .outputExists(message):
            errorResponse(code: "output_exists", message: message)
        case let .mergeFailed(message):
            errorResponse(code: "merge_failed", message: message)
        }
    }

    private func errorResponse(code: String, message: String) -> ProviderResponse {
        let payload = ["code": code, "message": message]
        let errorJson = (try? JSONSerialization.data(withJSONObject: payload))
            .flatMap { String(data: $0, encoding: .utf8) } ?? #"{"code":"provider_error"}"#
        return ProviderResponse(ok: false, payloadJson: "{}", errorJson: errorJson)
    }
}
