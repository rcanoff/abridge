@testable import ABridge
import Darwin
import Foundation
import Testing
import Vision

@Suite("VisionProviderRecognizeText")
struct VisionProviderRecognizeTextTests {
    @Test
    @MainActor
    func recognizeTextRejectsInvalidBase64() {
        let provider = VisionProvider(store: MockVisionStore())
        let response = provider.handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"not-valid-base64!!!"}"#
        )
        #expect(response.ok == false)
        #expect(response.errorJson?.contains("invalid_arguments") == true)
        #expect(response.errorJson?.contains("base64") == true)
    }

    @Test
    @MainActor
    func recognizeTextPreservesTheNativeFailureWithoutReturningResults() throws {
        let store = MockVisionStore()
        let failure = NSError(domain: VNErrorDomain, code: VNErrorCode.operationFailed.rawValue)
        store.error = failure
        let encoded = try VisionTestFixtures.sampleTextImageData().base64EncodedString()
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"\#(encoded)"}"#
        )

        #expect(!response.ok)
        let json = try #require(response.errorJson)
        let details = try JSONDecoder().decode([String: String].self, from: Data(json.utf8))
        #expect(details["code"] == "vision_error")
        #expect(details["message"] == failure.localizedDescription)
        #expect(response.payloadJson == "{}")
    }

    @Test
    @MainActor
    func recognizeTextReturnsSerializedResults() throws {
        let observations = try VisionTestFixtures.sampleRecognizedTextObservations()
        let store = MockVisionStore()
        store.observations = observations
        let provider = VisionProvider(store: store)
        let imageData = try VisionTestFixtures.sampleTextImageData()
        let encoded = imageData.base64EncodedString()

        let response = provider.handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"\#(encoded)"}"#
        )

        #expect(response.ok == true)
        let payloadData = try #require(response.payloadJson.data(using: .utf8))
        let decoded = try JSONSerialization.jsonObject(with: payloadData) as? [String: Any]
        let results = decoded?["results"] as? [[String: Any]]
        #expect(results?.isEmpty == false)
        #expect(results?.first?.keys.contains("candidates") == true)
    }

    @Test
    @MainActor
    func recognizeTextForwardsMaxCandidateCountToSerialization() throws {
        let observations = try VisionTestFixtures.sampleRecognizedTextObservations()
        let store = MockVisionStore()
        store.observations = observations
        let provider = VisionProvider(store: store)
        let imageData = try VisionTestFixtures.sampleTextImageData()
        let encoded = imageData.base64EncodedString()

        _ = provider.handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"\#(encoded)","max_candidate_count":2}"#
        )

        #expect(store.lastRequest?.maxCandidateCount == 2)
    }

    @Test
    @MainActor
    func recognizeTextReadsAnAbsoluteImagePath() throws {
        let imageData = try VisionTestFixtures.sampleTextImageData()
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("abridge-vision-\(UUID().uuidString).png")
        try imageData.write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }

        let store = MockVisionStore()
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_path":"\#(url.path)"}"#
        )
        #expect(response.ok == true)
        #expect(store.lastRequest?.imageData == imageData)
    }

    @Test
    @MainActor
    func recognizeTextRejectsBothImageSourcesAndARelativePath() {
        let provider = VisionProvider(store: MockVisionStore())
        let both = provider.handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"aGVsbG8=","image_path":"/tmp/receipt.png"}"#
        )
        #expect(both.ok == false)
        #expect(both.errorJson?.contains("exactly one of image_data or image_path") == true)

        let relative = provider.handle(
            operation: "recognize_text",
            payloadJson: #"{"image_path":"receipt.png"}"#
        )
        #expect(relative.ok == false)
        #expect(relative.errorJson?.contains("absolute path") == true)

        let missing = provider.handle(operation: "recognize_text", payloadJson: "{}")
        #expect(missing.ok == false)
        #expect(missing.errorJson?.contains("exactly one of image_data or image_path") == true)
    }

    @Test
    @MainActor
    func recognizeTextRejectsAnImageLargerThanTheFileCap() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("abridge-vision-\(UUID().uuidString).bin")
        let oversized = VisionImageLimits.maxFileBytes + 1
        FileManager.default.createFile(atPath: url.path, contents: nil)
        let handle = try FileHandle(forWritingTo: url)
        try handle.truncate(atOffset: UInt64(oversized))
        try handle.close()
        defer { try? FileManager.default.removeItem(at: url) }

        let response = VisionProvider(store: MockVisionStore()).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_path":"\#(url.path)"}"#
        )
        #expect(response.ok == false)
        #expect(response.errorJson?.contains("20 MiB") == true)
    }

    @Test
    @MainActor
    func recognizeTextRejectsAFifoBeforeReading() {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("abridge-vision-\(UUID().uuidString).fifo")
        #expect(mkfifo(url.path, 0o600) == 0)
        defer { try? FileManager.default.removeItem(at: url) }

        let response = VisionProvider(store: MockVisionStore()).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_path":"\#(url.path)"}"#
        )
        #expect(response.ok == false)
        #expect(response.errorJson?.contains("not a file") == true)
    }

    @Test(arguments: [
        "Library/Messages/Attachments", "Library/Group Containers/group.com.apple.notes/Media",
        "Library/Application Support/AddressBook",
    ])
    @MainActor
    func privateAppleDataIsNotAVisionInput(directory: String) throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? files.removeItem(at: root) }
        let folder = root.appendingPathComponent(directory)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        let image = folder.appendingPathComponent("private.png")
        try VisionTestFixtures.sampleTextImageData().write(to: image)
        let alias = root.appendingPathComponent("alias.png")
        try files.createSymbolicLink(at: alias, withDestinationURL: image)
        let store = MockVisionStore()
        let provider = VisionProvider(store: store)
        func refusal(_ path: URL) throws -> String {
            let response = provider.handle(operation: "recognize_text", payloadJson: #"{"image_path":"\#(path.path)"}"#)
            #expect(!response.ok)
            #expect(store.lastRequest == nil)
            let json = try #require(response.errorJson)
            return try #require(JSONDecoder().decode([String: String].self, from: Data(json.utf8))["message"])
        }
        let missing = try refusal(root.appendingPathComponent("absent.png"))
        #expect(missing.contains("image_path could not be read"))
        #expect(try refusal(image) == missing)
        #expect(try refusal(alias) == missing)
        try files.removeItem(at: image)
        #expect(try refusal(alias) == missing)
    }

    @Test
    @MainActor
    func privateExportsAreNotOrdinaryImagePaths() {
        let tmp = FileManager.default.temporaryDirectory
        let path = tmp.appending(path: "abridge-attachments/id/attachment.png")
        #expect(isPrivateImportPath(path: path.path))
        #expect(isPrivateImportPath(path: path.resolvingSymlinksInPath().path))
        let documents = tmp.appending(path: "Documents/abridge-attachments-test-plans/brief.png")
        #expect(!isPrivateImportPath(path: documents.path))
    }

    @Test
    @MainActor
    func recognizeTextFollowsASymlinkToARegularFile() throws {
        let imageData = try VisionTestFixtures.sampleTextImageData()
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("abridge-vision-\(UUID().uuidString).png")
        try imageData.write(to: file)
        let link = FileManager.default.temporaryDirectory
            .appendingPathComponent("abridge-vision-\(UUID().uuidString).link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: file)
        defer {
            try? FileManager.default.removeItem(at: link)
            try? FileManager.default.removeItem(at: file)
        }

        let store = MockVisionStore()
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_path":"\#(link.path)"}"#
        )
        #expect(response.ok == true)
        #expect(store.lastRequest?.imageData == imageData)
    }

    @Test
    @MainActor
    func recognizeTextDefaultsLanguageDetectionAndCorrectionOn() throws {
        let store = MockVisionStore()
        let encoded = try VisionTestFixtures.sampleTextImageData().base64EncodedString()
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: #"{"image_data":"\#(encoded)"}"#
        )
        #expect(response.ok == true)
        let request = try #require(store.lastRequest)
        #expect(request.automaticallyDetectsLanguage == true)
        #expect(request.usesLanguageCorrection == true)
        #expect(request.recognitionLanguages == nil)
    }

    @Test
    @MainActor
    func recognizeTextTurnsOffAutoDetectWhenLanguagesAreNamed() throws {
        let store = MockVisionStore()
        let encoded = try VisionTestFixtures.sampleTextImageData().base64EncodedString()
        let payloadJson = """
        {"image_data":"\(encoded)","recognition_languages":["pt-BR"],"uses_language_correction":false}
        """
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: payloadJson
        )
        #expect(response.ok == true)
        let request = try #require(store.lastRequest)
        #expect(request.recognitionLanguages == ["pt-BR"])
        #expect(request.automaticallyDetectsLanguage == false)
        #expect(request.usesLanguageCorrection == false)
    }

    @Test
    @MainActor
    func recognizeTextHonorsExplicitLanguageDetection() throws {
        let store = MockVisionStore()
        let encoded = try VisionTestFixtures.sampleTextImageData().base64EncodedString()
        let payloadJson = """
        {"image_data":"\(encoded)","recognition_languages":["pt-BR"],"automatically_detects_language":true}
        """
        let response = VisionProvider(store: store).handle(
            operation: "recognize_text",
            payloadJson: payloadJson
        )
        #expect(response.ok == true)
        let request = try #require(store.lastRequest)
        #expect(request.automaticallyDetectsLanguage == true)
        #expect(request.usesLanguageCorrection == true)
    }
}
