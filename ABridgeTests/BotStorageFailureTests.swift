@testable import ABridge
import Foundation
import Testing

@Suite("Bot storage failures")
@MainActor
struct BotStorageFailureTests {
    private let settings: AppSettings

    init() throws {
        let defaults = try #require(UserDefaults(suiteName: "BotStorageFailureTests.\(UUID().uuidString)"))
        settings = AppSettings(defaults: defaults)
    }

    @Test
    func failedMigrationDoesNotPublishLegacyAccessOrLeakStorageErrors() throws {
        let credential = try APIKeyFormatting.generateAPIKey()
        let storage = ReadOnlyStore(value: credential)
        let store = BotStore(settings: settings, calendars: nil, storage: storage)
        let message = try #require(store.loadError)
        #expect(message.contains(credential) == false)
        #expect(store.profiles.isEmpty)
        #expect(throws: BotStoreError.unavailable) { try store.replace([]) }
    }

    @Test
    func writeFailureDoesNotPublishAnUnpersistedBot() throws {
        let store = BotStore(settings: settings, calendars: nil, storage: ReadOnlyStore(value: nil))
        let bot = try BotStore.newProfile(name: "Work", client: "dot")
        #expect(throws: BotStoreError.saveFailed) { try store.replace([bot]) }
        #expect(store.profiles.isEmpty)
    }

    @Test
    func failedSourceDeletionDoesNotLeaveASecondCredential() throws {
        let source = try ReadOnlyStore(value: APIKeyFormatting.generateAPIKey())
        let destination = MockBearerTokenStore()
        #expect(throws: BotStoreError.unavailable) {
            try BearerTokenMigrator.migrate(from: source, to: destination)
        }
        #expect(try destination.loadBearerToken() == nil)
    }

    @Test
    func missingMigrationDestinationCannotRecreateLoadedAccess() throws {
        let source = try MockBearerTokenStore(storedToken: APIKeyFormatting.generateAPIKey())
        let store = BotStore(settings: settings, calendars: nil, storage: source)
        let previous = store.profiles
        try #require(previous.isEmpty == false)
        let missing = MockBearerTokenStore()
        store.useStorage(missing)
        #expect(store.profiles.isEmpty)
        #expect(store.loadError != nil)
        #expect(throws: BotStoreError.unavailable) { try store.replace(previous) }
        #expect(try missing.loadBearerToken() == nil)
    }

    @Test
    func fileReadsRejectSymlinksAndDoNotMigrateOtherFiles() throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let other = directory.appending(path: "other")
        let link = directory.appending(path: "api-key")
        let token = try APIKeyFormatting.generateAPIKey()
        try FileBearerTokenStore(fileURL: other).saveBearerToken(token)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: other)
        let store = BotStore(settings: settings, calendars: nil, storage: FileBearerTokenStore(fileURL: link))
        #expect(store.profiles.isEmpty)
        #expect(store.loadError != nil)
        #expect(try String(contentsOf: other, encoding: .utf8) == token)
    }

    @Test
    func debugAndReleaseFileStoresDoNotShareCredentials() {
        let release = FileBearerTokenStore.defaultFileURL(bundleIdentifier: "io.github.rcanoff.ABridge")
        let debug = FileBearerTokenStore.defaultFileURL(bundleIdentifier: "io.github.rcanoff.ABridge.debug")
        #expect(release.path.hasSuffix("/ABridge/api-key"))
        #expect(debug != release)
    }
}

private struct ReadOnlyStore: BearerTokenPersisting {
    let value: String?

    func loadBearerToken() throws -> String? {
        value
    }

    func saveBearerToken(_ token: String) throws {
        throw Failure(detail: token)
    }

    func deleteBearerToken() throws {
        throw Failure(detail: value)
    }

    private struct Failure: LocalizedError {
        let detail: String?
        var errorDescription: String? {
            detail
        }
    }
}
