import Foundation
import Testing

@Suite("Arm64OnlyBuildConfiguration")
struct Arm64OnlyBuildConfigurationTests {
    private var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    @Test
    func xcframeworkLibraryIsArm64Only() throws {
        // The build gate checks the archive itself with the selected Xcode's lipo.
        let framework = repoRoot.appending(path: "ABridgeCore/abridge_core.xcframework")
        let data = try Data(contentsOf: framework.appending(path: "Info.plist"))
        let plist = try PropertyListSerialization.propertyList(from: data, format: nil)
        let info = try #require(plist as? [String: Any])
        let libraries = try #require(info["AvailableLibraries"] as? [[String: Any]])
        try #require(libraries.count == 1)
        let library = libraries[0]
        #expect(library["SupportedPlatform"] as? String == "macos")
        #expect(library["SupportedArchitectures"] as? [String] == ["arm64"])
        #expect(library["LibraryIdentifier"] as? String == "macos-arm64")
        #expect(library["LibraryPath"] as? String == "libabridge_core.a")
        let archive = framework.appending(path: "macos-arm64/libabridge_core.a")
        #expect(FileManager.default.fileExists(atPath: archive.path))
    }

    @Test
    func projectYAMLDeclaresArm64OnlyAndMacOS26() throws {
        let projectYAML = repoRoot.appendingPathComponent("project.yml")
        let contents = try String(contentsOf: projectYAML, encoding: .utf8)
        #expect(contents.contains("ARCHS: arm64"))
        #expect(contents.contains("EXCLUDED_ARCHS: x86_64"))
        #expect(contents.contains("MACOSX_DEPLOYMENT_TARGET: \"26.0\""))
        #expect(!contents.contains("x86_64-apple-darwin"))
    }

    @Test
    func rustBuildScriptTargetsAArch64Only() throws {
        let script = repoRoot.appendingPathComponent("rust/build-macos.sh")
        let contents = try String(contentsOf: script, encoding: .utf8)
        #expect(contents.contains("aarch64-apple-darwin"))
        #expect(!contents.contains("x86_64-apple-darwin"))
        #expect(!contents.contains("lipo"))
    }
}
