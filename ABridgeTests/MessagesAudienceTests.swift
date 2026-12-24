import Foundation
import JavaScriptCore
import Testing

/// Execute the production script in an isolated JS engine, with no Apple Events or file access.
struct MessagesAudienceTests {
    @Test(arguments: [-1, 0, 1, 2])
    func checksRecipientsBeforeEveryPart(changeAfter: Int) throws {
        let script = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .appending(path: "rust/abridge_core/src/messages/send.js")
        let context = try #require(JSContext())
        try context.evaluateScript(String(contentsOf: script, encoding: .utf8))
        let output = try #require(context.evaluateScript("""
        var sent = [];
        function Application() {
            return {
                chats: {byId: function () { return {
                    id: function () { return "group"; },
                    participants: function () {
                        var people = ["b", "a"];
                        if (sent.length === \(changeAfter)) people.push("new");
                        return people.map(function (handle) {return {handle: function () {return handle;}};});
                    }
                }; }},
                send: function (part) {sent.push(part);}
            };
        }
        function Path(path) {return path;}
        function readRequest() {
            return JSON.stringify({chat_guid:"group", text:"hello", files:["one", "two"], expected_handles:["a", "b"]});
        }
        JSON.parse(run([]));
        """))
        let actual = try #require(context.objectForKeyedSubscript("sent")?.toArray() as? [String])
        let expected = ["hello", "one", "two"].prefix(changeAfter < 0 ? 3 : changeAfter)
        #expect(actual == Array(expected))
        #expect(output.forProperty("ok").toBool() == (changeAfter < 0))
        if changeAfter >= 0 {
            #expect(output.forProperty("reason").toString() == "target_changed")
            let phase = changeAfter == 0 ? "not_started" : "dispatch_started"
            #expect(output.forProperty("phase").toString() == phase)
        }
    }
}
