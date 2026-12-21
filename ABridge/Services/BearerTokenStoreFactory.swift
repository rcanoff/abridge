import Foundation

enum BearerTokenStoreFactory {
    static func make(useKeychain: Bool) -> any BearerTokenPersisting {
        if useKeychain {
            KeychainService()
        } else {
            FileBearerTokenStore()
        }
    }
}
