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
        case .experimental:
            "flask"
        case .mail:
            "envelope"
        case .activity:
            "waveform.path.ecg"
        case .general:
            "gearshape"
        }
    }

    static let rowInset: CGFloat = 10
}

/// Grouped Form caps the content width on macOS. Keep the sections, but let the detail pane size them.
struct SettingsForm<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        GeometryReader { bounds in
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    ForEach(sections: content) { section in
                        VStack(alignment: .leading, spacing: 8) {
                            section.header
                                .font(.headline)
                                .padding(.horizontal, SettingsDesign.rowInset)
                            VStack(spacing: 0) {
                                ForEach(section.content) { row in
                                    if row.id != section.content.first?.id {
                                        Divider().padding(.horizontal, SettingsDesign.rowInset)
                                    }
                                    row.frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(SettingsDesign.rowInset)
                                }
                            }
                            .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 12))
                            section.footer
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, SettingsDesign.rowInset)
                        }
                    }
                }
                .padding(20)
                .frame(minHeight: bounds.size.height, alignment: .topLeading)
            }
        }
        .labeledContentStyle(SettingsControlStyle())
        .toggleStyle(SettingsSwitchStyle())
        .scrollBounceBehavior(.basedOnSize)
    }
}

private struct SettingsControlStyle: LabeledContentStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack {
            configuration.label
            Spacer()
            configuration.content
        }
    }
}

private struct SettingsSwitchStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        LabeledContent {
            Toggle(configuration).labelsHidden().toggleStyle(.switch).fixedSize()
        } label: {
            VStack(alignment: .leading, spacing: 2) { configuration.label }
        }
    }
}
