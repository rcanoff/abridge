import SwiftUI

/// How much of an app one agent can use. A grant with neither tools nor resources never shared anything.
enum BotResourceScope: Hashable {
    case noAccess, selected, all

    init(_ grant: BotGrant) {
        if let resources = grant.resources {
            self = resources.isEmpty ? .noAccess : .selected
        } else {
            self = grant.tools.isEmpty ? .noAccess : .all
        }
    }

    var isAll: Bool {
        get { self == .all }
        set { self = newValue ? .all : .selected }
    }
}

struct BotResourceSelection: View {
    let kind: ProviderPermissionKind
    let noun: String
    let botName: String
    let resources: [BotResource]
    @Binding var scope: BotResourceScope
    @Binding var selected: Set<String>
    @Environment(\.agentCatalogReady) private var ready
    @Environment(\.colorScheme) private var scheme
    @State private var query = ""

    var body: some View {
        let style = BotStyle(scheme: scheme)
        VStack(alignment: .leading, spacing: 8) {
            Text("Shared \(noun)s").fontWeight(.semibold).accessibilityAddTraits(.isHeader)
            Picker("Shared \(noun)s", selection: $scope) {
                Text("None").tag(BotResourceScope.noAccess)
                Text("Selected").tag(BotResourceScope.selected)
                Text("All").tag(BotResourceScope.all)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            Text(explanation)
                .font(.system(size: 12))
                .foregroundStyle(style.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if scope == .selected {
                BotCatalogStatus()
                HStack(spacing: 8) {
                    TextField("Search \(noun)s", text: $query).textFieldStyle(.roundedBorder)
                    Text("\(selected.count) selected").foregroundStyle(style.secondary)
                    Button("Clear") { selected.removeAll() }
                        .buttonStyle(.link)
                        .disabled(selected.isEmpty)
                        .accessibilityLabel("Clear selected \(noun)s")
                }
                .font(.system(size: 12))
                choices(style)
                if ready { unavailable(style) }
            }
        }
        .padding(.horizontal, 4)
        .padding(.top, 19)
    }

    @ViewBuilder private func choices(_ style: BotStyle) -> some View {
        let matches = query.isEmpty ? resources : resources.filter { $0.title.localizedStandardContains(query) }
        if !matches.isEmpty {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 1) {
                    ForEach(matches) { resource in
                        Toggle(isOn: $selected.membership(resource.id)) {
                            Text(resource.title).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .help(resource.title)
                    }
                }
                .toggleStyle(BotChoiceStyle())
                .padding(3)
            }
            .frame(height: min(CGFloat(matches.count) * 37 + 6, 220))
            .background(style.card, in: .rect(cornerRadius: 11))
        } else if ready {
            Text(resources.isEmpty ? "No \(noun)s available." : "No matching \(noun)s.")
                .font(.system(size: 12)).foregroundStyle(style.secondary)
        }
    }

    @ViewBuilder private func unavailable(_ style: BotStyle) -> some View {
        let missing = selected.subtracting(resources.map(\.id))
        if !missing.isEmpty {
            HStack(spacing: 8) {
                Text("\(missing.count) unavailable. The agent can’t use unavailable \(noun)s.")
                    .foregroundStyle(style.orange)
                Button("Remove unavailable") { selected.subtract(missing) }.buttonStyle(.link)
            }
            .font(.system(size: 12))
        }
    }

    private var explanation: String {
        switch scope {
        case .noAccess:
            return "\(botName) can’t use \(kind.title)."
        case .all:
            return "All \(noun)s, including new ones, will be shared."
        case .selected:
            let detail = switch kind {
            case .messages: " It can’t start a new chat. If a group’s members change, select that chat again."
            case .notes: " Subfolders aren’t included, and smart folders can’t be selected. "
                + "A note follows the folder it is in."
            case .contacts: " Each card is separate. Linked cards aren’t included."
            default: ""
            }
            return "Only selected \(noun)s are visible to \(botName)." + detail
        }
    }
}
