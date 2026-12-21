import Foundation

enum BearerTokenMigrator {
    static func migrate(from source: any BearerTokenPersisting, to destination: any BearerTokenPersisting) throws {
        do {
            guard try destination.loadBearerToken() == nil else {
                throw BotStoreError.unavailable
            }
            guard let record = try source.loadBearerToken() else { return }
            try destination.saveBearerToken(record)
            do {
                try source.deleteBearerToken()
            } catch {
                try? destination.deleteBearerToken()
                throw error
            }
        } catch {
            throw BotStoreError.unavailable
        }
    }
}
