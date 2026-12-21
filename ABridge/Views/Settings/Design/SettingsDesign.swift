import SwiftUI

enum SettingsDesign {
    static let popoverSpacing: CGFloat = 12
    static let sectionSpacing: CGFloat = 16
    static let glassCornerRadius: CGFloat = 12

    static func symbol(for tab: SettingsTab) -> String {
        switch tab {
        case .overview:
            "square.grid.2x2"
        case .mcp:
            "point.3.connected.trianglepath.dotted"
        case .permissions:
            "lock.shield"
        case .mail:
            "envelope"
        case .activity:
            "waveform.path.ecg"
        case .general:
            "gearshape"
        }
    }
}
