import SwiftUI

struct MenuBarServerStatus {
    let label: String
    let color: Color
    let symbol: String
    let actionSymbol: String

    init(_ state: ServerRunState, isPaused: Bool) {
        label = "MCP Server \(isPaused ? "Paused" : state.displayName)"
        if isPaused {
            (color, symbol, actionSymbol) = (.orange, "pause.circle.fill", "play.fill")
            return
        }

        switch state {
        case .running:
            (color, symbol, actionSymbol) = (.green, "checkmark.circle.fill", "pause.fill")
        case .stopped:
            (color, symbol, actionSymbol) = (.red, "stop.circle.fill", "play.fill")
        case .starting:
            (color, symbol, actionSymbol) = (.yellow, "clock.fill", "hourglass")
        case .error:
            (color, symbol, actionSymbol) = (.red, "exclamationmark.triangle.fill", "arrow.clockwise")
        }
    }
}

enum MenuBarEndpointFormatting {
    static func endpointURL(port: UInt16) -> String {
        "http://127.0.0.1:\(port)/mcp"
    }
}
