struct BotResource: Identifiable, Hashable {
    let id: String
    let title: String
    /// Whether an agent limited to selected chats can send to this one. Always false outside Messages.
    var supportsSelectedSend = false
}
