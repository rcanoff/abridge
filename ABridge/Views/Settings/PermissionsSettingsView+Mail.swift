import SwiftUI

struct MailPermissionInfo: View {
    @Environment(\.dismiss) private var dismiss
    let issue: String?
    let openMail: (() -> Void)?

    var body: some View {
        Section("Mail accounts") {
            HStack {
                Text(issue ?? "Sending and changes also need permission on each account.")
                Spacer()
                if let openMail {
                    Button("Go to Mail") {
                        dismiss()
                        openMail()
                    }
                }
            }
        }
    }
}
