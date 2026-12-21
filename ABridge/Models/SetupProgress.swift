import Foundation

enum SetupProgress: String, CaseIterable {
    case start = "Start server"
    case apps = "Choose apps"
    case connect = "Connect"
    case verify = "Verify"

    private static let key = "initialSetupStep"

    @MainActor
    static func initialStep(for settings: AppSettings, defaults: UserDefaults = .standard) -> Self? {
        if let step = defaults.string(forKey: key) { return Self(rawValue: step) }
        return settings.hasSavedConfiguration ? nil : .start
    }

    func save(in defaults: UserDefaults = .standard) {
        defaults.set(rawValue, forKey: Self.key)
    }

    static func finish(in defaults: UserDefaults = .standard) {
        defaults.set("finished", forKey: key)
    }
}
