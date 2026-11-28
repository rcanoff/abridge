import SwiftUI

extension PermissionsSettingsView {
    var mailOSWiring: ProviderOSWiring {
        ProviderOSWiring(
            title: nil,
            statusLabel: "Uses the accounts in the Mail tab — no macOS privacy permission required.",
            grantsReadAccess: true,
            isDeniedOrRestricted: false,
            isRequesting: false,
            onRequest: {},
            onOpenSettings: {}
        )
    }

    /// Mail tools exist only for configured accounts, so the card stays off until one is added.
    func unavailableHint(for kind: ProviderPermissionKind) -> String? {
        guard kind == .mail, settingsStore.appSettings.mailAccounts.isEmpty else { return nil }
        return "Add an account in the Mail tab first."
    }
}
