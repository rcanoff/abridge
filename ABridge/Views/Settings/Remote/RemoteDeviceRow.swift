import SwiftUI

struct RemoteDeviceRow: View {
    let device: RemoteDevice
    let bot: String?
    let revoke: () -> Void
    @State private var confirming = false

    var body: some View {
        let fingerprint = String(device.id.prefix(16))
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                Text(device.name).fontWeight(.medium)
                Text("\(bot ?? "Unknown agent") · \(fingerprint)")
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            Spacer()
            Button("Revoke…", role: .destructive) { confirming = true }
                .confirmationDialog("Revoke access for \(device.name)?", isPresented: $confirming,
                                    titleVisibility: .visible)
                {
                    Button("Revoke Access", role: .destructive, action: revoke)
                } message: {
                    Text("The device with fingerprint \(fingerprint) will need to pair again. "
                        + "Other devices keep their access.")
                }
        }
    }
}
