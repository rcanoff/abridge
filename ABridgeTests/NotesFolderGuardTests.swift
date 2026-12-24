import Foundation
import JavaScriptCore
import Testing

/// Execute the production script against fake Notes objects, with no Apple Events or file access.
struct NotesFolderGuardTests {
    @Test(arguments: ["update_note", "move_note"], [true, false])
    func refusesAnotherSourceBeforeReadingIt(action: String, wrongNote: Bool) throws {
        let outcome = try run(
            action,
            noteID: wrongNote ? "other" : "note",
            folders: [wrongNote ? "allowed" : "hidden"]
        )
        #expect(outcome.failure == "CHANGED")
        #expect(outcome.log.isEmpty)
    }

    @Test(arguments: zip(["update_note", "move_note"], [["modificationDate", "attachments"], []]))
    func refusesASourceThatLeavesDuringTheChecks(action: String, reads: [String]) throws {
        let outcome = try run(action, folders: ["allowed", "hidden"])
        #expect(outcome.failure == "CHANGED")
        #expect(outcome.log == reads)
    }

    @Test(arguments: ["create_note", "move_note"])
    func refusesAnotherDestination(action: String) throws {
        let outcome = try run(action, destination: "other")
        #expect(outcome.failure == "CHANGED")
        #expect(outcome.log.isEmpty)
    }

    @Test(arguments: ["create_note", "move_note"])
    func writesNothingWhenTheDestinationIsMissing(action: String) throws {
        let outcome = try run(action, destination: nil)
        #expect(outcome.failure == "Can't get object.")
        #expect(outcome.log.isEmpty)
    }

    @Test(arguments: zip(
        ["create_note", "update_note", "move_note"],
        [["make"], ["modificationDate", "attachments", "body"], ["move"]]
    ))
    func writesToMatchingTargets(action: String, log: [String]) throws {
        let outcome = try run(action)
        #expect(outcome.failure == nil)
        #expect(outcome.log == log)
    }

    @Test(arguments: zip(
        ["create_note", "update_note", "move_note"],
        [["make"], ["modificationDate", "attachments", "body"], ["move"]]
    ))
    func unrestrictedWritesSkipTheGuards(action: String, log: [String]) throws {
        let outcome = try run(action, selected: false, noteID: "other", folders: ["hidden"], destination: "other")
        #expect(outcome.failure == nil)
        #expect(outcome.log == log)
    }

    private struct Outcome {
        /// Content reads and writes, in order. Identity reads are not logged.
        let log: [String]
        let failure: String?
    }

    /// `folders` is what the live note reports as its folder on each check; the last one repeats.
    private func run(
        _ action: String,
        selected: Bool = true,
        noteID: String = "note",
        folders: [String] = ["allowed"],
        destination: String? = "destination"
    ) throws -> Outcome {
        let script = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .appending(path: "rust/abridge_core/src/notes/write.js")
        let context = try #require(JSContext())
        try context.evaluateScript(String(contentsOf: script, encoding: .utf8))
        context.evaluateScript(Self.fakeNotes)

        var live: [String: Any] = ["note": noteID, "folders": folders]
        live["destination"] = destination
        context.setObject(live, forKeyedSubscript: "live" as NSString)
        try #require(context.exception == nil)

        var request: [String: Any] = [
            "action": action,
            "note_id": "note",
            "folder_id": "destination",
            "body": "new",
            "modification_ms": 0,
            "attachment_count": 0,
            "note_changed_error": "CHANGED",
        ]
        if selected {
            request["expected_folder_id"] = action == "create_note" ? "destination" : "allowed"
        }
        let data = try JSONSerialization.data(withJSONObject: request)
        let json = try #require(String(data: data, encoding: .utf8))
        let entry = try #require(context.objectForKeyedSubscript("run"))
        entry.call(withArguments: [[json]])

        let log = try #require(context.objectForKeyedSubscript("log")?.toArray() as? [String])
        return Outcome(log: log, failure: context.exception?.forProperty("message")?.toString())
    }

    private static let fakeNotes = """
    var log = [];
    function Application() {
        var note = {
            id: function () { return live.note; },
            container: function () { return {
                id: function () { return live.folders.length > 1 ? live.folders.shift() : live.folders[0]; }
            }; },
            modificationDate: function () {
                log.push("modificationDate");
                return {getTime: function () { return 0; }};
            },
            attachments: function () { log.push("attachments"); return []; },
            set body(value) { log.push("body"); }
        };
        var folder = {id: function () {
            if (live.destination === undefined) throw new Error("Can't get object.");
            return live.destination;
        }};
        return {
            notes: {byId: function () { return note; }},
            folders: {byId: function () { return folder; }},
            make: function (options) {
                if (options.at !== folder) throw new Error("Wrong creation folder");
                log.push("make");
                return {id: function () { return "created"; }};
            },
            move: function (subject, options) {
                if (subject !== note || options.to !== folder) throw new Error("Wrong note or destination");
                log.push("move");
            }
        };
    }
    """
}
