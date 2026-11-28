import AppKit
import Foundation
import WebKit

/// Renders on the main queue and waits off-main, like MapKit: WebKit needs the main run loop free.
struct LiveWebKitPDFRenderer: WebKitPDFRendering {
    func renderPDF(html: String, options: WebKitRenderOptions) throws -> Data {
        let result = MainQueueCallbackWait<WebKitProviderError>.AsyncBridgeResult<Data>()
        let timeout = options.timeout
        let allowRemoteImages = options.allowRemoteImages
        // The job ends itself at `timeout`; the outer wait only guards against a stuck main queue.
        try MainQueueCallbackWait<WebKitProviderError>.waitForCompletion(
            operation: "WebKit render_pdf",
            timeout: timeout + 10
        ) { complete in
            MainActor.assumeIsolated {
                WebKitPDFRenderJob.start(
                    html: html,
                    allowRemoteImages: allowRemoteImages,
                    timeout: timeout
                ) { outcome in
                    switch outcome {
                    case let .success(data): result.setValue(data)
                    case let .failure(error): result.setError(error)
                    }
                    complete()
                }
            }
        }
        return try result.get()
    }
}

/// Letter pages (8.5 × 11 in) with 1 in margins.
enum WebKitPDFPageLayout {
    static let paperSize = NSSize(width: 612, height: 792)
    static let margin: CGFloat = 72

    static var contentWidth: CGFloat {
        paperSize.width - 2 * margin
    }

    static var contentHeight: CGFloat {
        paperSize.height - 2 * margin
    }
}

/// One offscreen render: a non-persistent web view with JavaScript off, a content rule list that
/// blocks every load except `about:` and `data:` (and, in remote-image mode, `https` images),
/// and a navigation policy that allows only the initial `loadHTMLString`. Printing paginates the
/// page like WebKit's own print path.
@MainActor
final class WebKitPDFRenderJob: NSObject, WKNavigationDelegate {
    typealias Completion = @MainActor (Result<Data, WebKitProviderError>) -> Void

    private static var activeJobs: [ObjectIdentifier: WebKitPDFRenderJob] = [:]
    private static var cachedRuleLists: [Bool: WKContentRuleList] = [:]
    static let blockingRules = """
    [
      {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
      {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
      {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}}
    ]
    """
    /// Images (img and CSS backgrounds) over https only (plain http images stay blocked and don't
    /// render); scripts, styles, fonts, frames, media and fetches stay blocked, and the last rule
    /// strips cookies from whatever still loads.
    static let remoteImageRules = """
    [
      {"trigger": {"url-filter": ".*"}, "action": {"type": "block"}},
      {"trigger": {"url-filter": "^about:"}, "action": {"type": "ignore-previous-rules"}},
      {"trigger": {"url-filter": "^data:"}, "action": {"type": "ignore-previous-rules"}},
      {"trigger": {"url-filter": "^https://", "resource-type": ["image"]},
       "action": {"type": "ignore-previous-rules"}},
      {"trigger": {"url-filter": ".*"}, "action": {"type": "block-cookies"}}
    ]
    """

    private let html: String
    private var completion: Completion?
    private var webView: WKWebView?
    private var window: NSWindow?
    private var timeoutTimer: Timer?
    private var outputDirectory: URL?
    private var allowedNavigationStarted = false

    private init(html: String, completion: @escaping Completion) {
        self.html = html
        self.completion = completion
    }

    static func start(
        html: String,
        allowRemoteImages: Bool,
        timeout: TimeInterval,
        completion: @escaping Completion
    ) {
        let job = WebKitPDFRenderJob(html: html, completion: completion)
        activeJobs[ObjectIdentifier(job)] = job
        job.timeoutTimer = Timer.scheduledTimer(withTimeInterval: timeout, repeats: false) { [weak job] _ in
            MainActor.assumeIsolated { job?.finish(.failure(.timedOut)) }
        }
        withRuleList(allowRemoteImages: allowRemoteImages) { result in
            switch result {
            case let .success(ruleList): job.load(ruleList: ruleList)
            case let .failure(error): job.finish(.failure(error))
            }
        }
    }

    private static func withRuleList(
        allowRemoteImages: Bool,
        _ body: @escaping @MainActor (Result<WKContentRuleList, WebKitProviderError>) -> Void
    ) {
        if let cached = cachedRuleLists[allowRemoteImages] {
            body(.success(cached))
            return
        }
        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: allowRemoteImages
                ? "abridge-webkit-pdf-remote-images-only"
                : "abridge-webkit-pdf-block-network",
            encodedContentRuleList: allowRemoteImages ? remoteImageRules : blockingRules
        ) { ruleList, _ in
            MainActor.assumeIsolated {
                guard let ruleList else {
                    body(.failure(.renderFailed("Could not block network loads, so the page was not rendered")))
                    return
                }
                cachedRuleLists[allowRemoteImages] = ruleList
                body(.success(ruleList))
            }
        }
    }

    private func load(ruleList: WKContentRuleList) {
        guard completion != nil else { return }
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.userContentController.add(ruleList)

        let frame = NSRect(
            x: 0,
            y: 0,
            width: WebKitPDFPageLayout.contentWidth,
            height: WebKitPDFPageLayout.contentHeight
        )
        let webView = WKWebView(frame: frame, configuration: configuration)
        webView.navigationDelegate = self
        // Printing needs the view in a window; this one is never shown.
        let window = NSWindow(
            contentRect: frame.offsetBy(dx: -20000, dy: -20000),
            styleMask: [.borderless],
            backing: .buffered,
            defer: true
        )
        window.isReleasedWhenClosed = false
        window.contentView = webView
        self.webView = webView
        self.window = window
        webView.loadHTMLString(html, baseURL: URL(string: "about:blank"))
    }

    func webView(
        _: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void
    ) {
        let isInitialLoad = !allowedNavigationStarted
            && navigationAction.targetFrame?.isMainFrame == true
            && navigationAction.request.url?.scheme == "about"
        if isInitialLoad {
            allowedNavigationStarted = true
            decisionHandler(.allow)
        } else {
            decisionHandler(.cancel)
        }
    }

    /// Only TLS server trust is evaluated (so https images verify normally); sign-in challenges
    /// are cancelled, so no credentials are ever sent.
    func webView(
        _: WKWebView,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping @MainActor @Sendable (URLSession.AuthChallengeDisposition, URLCredential?)
            -> Void
    ) {
        if challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust {
            completionHandler(.performDefaultHandling, nil)
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    func webView(_: WKWebView, didFail _: WKNavigation!, withError error: any Error) {
        finish(.failure(.renderFailed("The page failed to load: \(error.localizedDescription)")))
    }

    func webView(_: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: any Error) {
        finish(.failure(.renderFailed("The page failed to load: \(error.localizedDescription)")))
    }

    func webViewWebContentProcessDidTerminate(_: WKWebView) {
        finish(.failure(.renderFailed("The web content process ended while rendering")))
    }

    func webView(_ webView: WKWebView, didFinish _: WKNavigation!) {
        guard completion != nil, let window else { return }
        do {
            let directory = try Self.makePrivateDirectory()
            outputDirectory = directory
            let output = directory.appending(path: "page.pdf")
            let operation = webView.printOperation(with: Self.printInfo(savingTo: output))
            operation.showsPrintPanel = false
            operation.showsProgressPanel = false
            operation.view?.frame = webView.bounds
            operation.runModal(
                for: window,
                delegate: self,
                didRun: #selector(printOperationDidRun(_:success:contextInfo:)),
                contextInfo: nil
            )
        } catch {
            finish(.failure(.renderFailed("Could not prepare the PDF output")))
        }
    }

    /// AppKit calls this on the print operation's own thread, not the main thread.
    @objc private nonisolated func printOperationDidRun(
        _: NSPrintOperation,
        success: Bool,
        contextInfo _: UnsafeMutableRawPointer?
    ) {
        DispatchQueue.main.async {
            MainActor.assumeIsolated { self.printDidFinish(success: success) }
        }
    }

    private func printDidFinish(success: Bool) {
        guard success, let file = outputDirectory?.appending(path: "page.pdf"),
              let data = try? Data(contentsOf: file), data.starts(with: Data("%PDF".utf8))
        else {
            finish(.failure(.renderFailed("WebKit did not produce a PDF")))
            return
        }
        finish(.success(data))
    }

    private func finish(_ result: Result<Data, WebKitProviderError>) {
        guard let completion else { return }
        self.completion = nil
        timeoutTimer?.invalidate()
        timeoutTimer = nil
        webView?.stopLoading()
        webView?.navigationDelegate = nil
        window?.contentView = nil
        window?.close()
        webView = nil
        window = nil
        if let outputDirectory {
            try? FileManager.default.removeItem(at: outputDirectory)
        }
        outputDirectory = nil
        Self.activeJobs[ObjectIdentifier(self)] = nil
        completion(result)
    }

    private static func printInfo(savingTo url: URL) -> NSPrintInfo {
        let info = NSPrintInfo()
        info.paperSize = WebKitPDFPageLayout.paperSize
        info.orientation = .portrait
        info.topMargin = WebKitPDFPageLayout.margin
        info.bottomMargin = WebKitPDFPageLayout.margin
        info.leftMargin = WebKitPDFPageLayout.margin
        info.rightMargin = WebKitPDFPageLayout.margin
        info.horizontalPagination = .fit
        info.verticalPagination = .automatic
        info.isHorizontallyCentered = false
        info.isVerticallyCentered = false
        info.jobDisposition = .save
        info.dictionary()[NSPrintInfo.AttributeKey.jobSavingURL] = url
        return info
    }

    /// Print can only save to a file: a `0700` directory that `finish` removes at once.
    private static func makePrivateDirectory() throws -> URL {
        let directory = FileManager.default.temporaryDirectory
            .appending(path: "abridge-pdf-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(
            at: directory,
            withIntermediateDirectories: false,
            attributes: [.posixPermissions: 0o700]
        )
        return directory
    }
}
