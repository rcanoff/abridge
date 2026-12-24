import Foundation

/// Synchronous FFI entry point from Rust background threads. EventKit types are `@MainActor`;
/// this type is `Sendable` because it stores only a main-actor factory closure and hops to the
/// main thread before touching EventKit.
final class AppleProviderBridge: ProviderBridge, ApprovalBridge, Sendable {
    private let approvals: ActionApprovalCenter?
    private let makeEventKitProvider: @MainActor @Sendable () -> EventKitProvider
    private let makeContactsProvider: @MainActor @Sendable () -> ContactsProvider
    /// Not MainActor: MapKit handle waits off-main; a full `main.sync` hop deadlocks MapKit network APIs.
    private let makeMapKitProvider: @Sendable () -> MapKitProvider
    /// Not MainActor: Core Location handle waits off-main; a full `main.sync` hop deadlocks delegate callbacks.
    private let makeCoreLocationProvider: @Sendable () -> CoreLocationProvider
    /// Not MainActor: Vision runs on its own worker thread so long requests never block the UI.
    private let makeVisionProvider: @Sendable () -> VisionProvider
    /// Not MainActor: the PDF renderer starts WebKit on main and waits off-main for it.
    private let makeWebKitProvider: @Sendable () -> WebKitProvider

    init(
        approvals: ActionApprovalCenter? = nil,
        makeEventKitProvider: @escaping @MainActor @Sendable () -> EventKitProvider = {
            LiveEventKitEnvironment.sharedProvider
        },
        makeContactsProvider: @escaping @MainActor @Sendable () -> ContactsProvider = {
            LiveContactsEnvironment.sharedProvider
        },
        makeMapKitProvider: @escaping @Sendable () -> MapKitProvider = {
            LiveMapKitEnvironment.sharedProvider
        },
        makeCoreLocationProvider: @escaping @Sendable () -> CoreLocationProvider = {
            LiveCoreLocationEnvironment.sharedProvider
        },
        makeVisionProvider: @escaping @Sendable () -> VisionProvider = {
            LiveVisionEnvironment.sharedProvider
        },
        makeWebKitProvider: @escaping @Sendable () -> WebKitProvider = {
            LiveWebKitEnvironment.sharedProvider
        }
    ) {
        self.approvals = approvals
        self.makeEventKitProvider = makeEventKitProvider
        self.makeContactsProvider = makeContactsProvider
        self.makeMapKitProvider = makeMapKitProvider
        self.makeCoreLocationProvider = makeCoreLocationProvider
        self.makeVisionProvider = makeVisionProvider
        self.makeWebKitProvider = makeWebKitProvider
    }

    /// Test seam: capture the injected provider on the main actor; the factory runs only inside
    /// `performOnMainActor`, so the `EventKitProvider` reference is never read off the main actor.
    @MainActor
    convenience init(eventKitProvider: EventKitProvider) {
        self.init(makeEventKitProvider: { [eventKitProvider] in eventKitProvider })
    }

    /// Test seam: capture the injected contacts provider on the main actor.
    @MainActor
    convenience init(contactsProvider: ContactsProvider) {
        self.init(makeContactsProvider: { [contactsProvider] in contactsProvider })
    }

    /// Test seam: capture the injected MapKit provider.
    convenience init(mapKitProvider: MapKitProvider) {
        nonisolated(unsafe) let provider = mapKitProvider
        self.init(makeMapKitProvider: { provider })
    }

    /// Test seam: capture the injected Core Location provider.
    convenience init(coreLocationProvider: CoreLocationProvider) {
        nonisolated(unsafe) let provider = coreLocationProvider
        self.init(makeCoreLocationProvider: { provider })
    }

    /// Test seam: capture the injected Vision provider.
    convenience init(visionProvider: VisionProvider) {
        self.init(makeVisionProvider: { visionProvider })
    }

    /// Test seam: inject the WebKit provider.
    convenience init(webKitProvider: WebKitProvider) {
        self.init(makeWebKitProvider: { webKitProvider })
    }

    func requestApproval(ticket: ActionApproval, previewJson: String) {
        guard let approvals else { return ticket.decide(allow: false) }
        Task { @MainActor in approvals.submit(ticket, previewJSON: previewJson) }
    }

    private enum Preparation {
        case invalid(ProviderResponse)
        case pending(NativeActionReview)
    }

    func callWithApproval(request: ProviderRequest, ticket: ActionApproval) -> ProviderResponse {
        guard let approvals, !Thread.isMainThread, ticket.isPending() else {
            ticket.decide(allow: false)
            return ticket.failure()
        }
        let preparation = Self.performOnMainActor {
            self.prepare(request, ticket: ticket, approvals: approvals)
        }
        switch preparation {
        case let .invalid(error): return error
        case let .pending(review):
            // Only the Rust blocking worker waits. Main stays free for reads, settings and revocation.
            guard ticket.waitForDecision() else { return ticket.failure() }
            return Self.performOnMainActor {
                guard let response = review.execute(ifAuthorized: {
                    approvals.authorize(ticket) && ticket.beginExecution()
                }) else {
                    ticket.targetChanged()
                    return ticket.failure()
                }
                return response
            }
        }
    }

    @MainActor
    private func prepare(_ request: ProviderRequest, ticket: ActionApproval,
                         approvals: ActionApprovalCenter) -> Preparation
    {
        guard approvals.authorize(ticket), ticket.isPending(),
              NativeActionReview.supports(request, tool: ticket.toolName()),
              let review = try? NativeActionReview(payload: request.payloadJson, run: { gate in
                  if request.provider == "eventkit" {
                      return self.makeEventKitProvider().scoped(for: request, review: gate)
                          .handle(operation: request.operation, payloadJson: request.payloadJson)
                  }
                  return self.makeContactsProvider().scoped(for: request, review: gate)
                      .handle(operation: request.operation, payloadJson: request.payloadJson)
              })
        else {
            ticket.decide(allow: false)
            return .invalid(ticket.failure())
        }
        if let error = review.prepare() { return .invalid(error) }
        guard let preview = review.previewJSON else {
            ticket.decide(allow: false)
            return .invalid(ticket.failure())
        }
        approvals.submit(ticket, previewJSON: preview)
        return .pending(review)
    }

    func callProvider(request: ProviderRequest) -> ProviderResponse {
        switch request.provider {
        case "eventkit":
            return Self.performOnMainActor { [makeEventKitProvider] in
                let provider = makeEventKitProvider().scoped(for: request)
                return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
            }
        case "contacts":
            return Self.performOnMainActor { [makeContactsProvider] in
                let provider = makeContactsProvider().scoped(for: request)
                return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
            }
        case "mapkit":
            // Do not use `performOnMainActor` / `main.sync` for the whole call. MapKit network
            // APIs never complete while the main queue is blocked; the store waits off-main.
            let provider = makeMapKitProvider()
            return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
        case "corelocation":
            // Do not use `performOnMainActor` / `main.sync` for the whole call. Core Location
            // delegate callbacks never fire while the main queue is blocked; the store waits off-main.
            let provider = makeCoreLocationProvider()
            return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
        case "vision":
            let provider = makeVisionProvider()
            return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
        case "webkit":
            // Do not use `performOnMainActor` / `main.sync`: WebKit loads and prints only while the
            // main run loop runs; the renderer starts on main and waits off-main.
            let provider = makeWebKitProvider()
            return provider.handle(operation: request.operation, payloadJson: request.payloadJson)
        default:
            let payload: [String: String] = [
                "code": "unknown_provider",
                "message": "Unknown provider: \(request.provider)",
            ]
            let errorJson = (try? JSONSerialization.data(withJSONObject: payload))
                .flatMap { String(data: $0, encoding: .utf8) } ?? #"{"code":"unknown_provider"}"#
            return ProviderResponse(ok: false, payloadJson: "{}", errorJson: errorJson)
        }
    }

    /// Hop to the main actor for synchronous FFI callbacks without `DispatchQueue.main.sync` deadlock:
    /// callers already on the main thread run inline; all other threads block on `main.sync`.
    /// `assumeIsolated` is safe in both branches because main-thread execution implies main-actor isolation.
    private static func performOnMainActor<T: Sendable>(_ work: @MainActor @Sendable () -> T) -> T {
        if Thread.isMainThread {
            return MainActor.assumeIsolated(work)
        }

        return DispatchQueue.main.sync {
            dispatchPrecondition(condition: .onQueue(.main))
            return MainActor.assumeIsolated(work)
        }
    }
}
