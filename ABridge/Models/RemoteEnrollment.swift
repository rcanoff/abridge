/// One disposable invitation, bound to the exact profile and server run it was created for.
/// Compare by identity: a cancelled request must never act on the next one.
@MainActor
final class RemoteEnrollment {
    let bot: BotProfile
    let generation: Int
    var session: (any RemotePairingProtocol)?
    var approving = false

    init(bot: BotProfile, generation: Int) {
        self.bot = bot
        self.generation = generation
    }
}
