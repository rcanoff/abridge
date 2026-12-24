import Foundation
import JavaScriptCore
import Testing

/// Execute the production script in an isolated JS engine, with no Apple Events or file access.
struct MessagesAudienceTests {
    /// No `expected_service`: the mock has no account, so reading it would fail the send.
    @Test(arguments: [-1, 0, 1, 2])
    func checksRecipientsBeforeEveryPart(changeAfter: Int) throws {
        let (sent, output) = try runScript(
            chat: """
            {
                id: function () { return "group"; },
                participants: function () {
                    return people(sent.length === \(changeAfter) ? ["b", "a", "new"] : ["b", "a"]);
                }
            }
            """
        )
        if changeAfter < 0 {
            #expect(sent == ["hello", "one", "two"])
            #expect(output.forProperty("ok").toBool())
        } else {
            expectTargetChanged(sent: sent, output: output, before: changeAfter)
        }
    }

    @Test(arguments: [("imessage", "iMessage"), ("sms", "SMS"), ("rcs", "RCS")])
    func sendsEveryPartOnTheExpectedService(expected: String, live: String) throws {
        let (sent, output) = try runScript(
            chat: selectedChat(id: "\"group\"", service: "\"\(live)\""),
            expectedService: expected
        )
        #expect(sent == ["hello", "one", "two"])
        #expect(output.forProperty("ok").toBool())
    }

    /// 0 is a chat that never matched; 1 and 2 replace it before the first and second file.
    @Test(arguments: [0, 1, 2])
    func stopsWhenTheServiceDiffers(part: Int) throws {
        let (sent, output) = try runScript(
            chat: selectedChat(id: "\"group\"", service: "sent.length === \(part) ? \"SMS\" : \"iMessage\""),
            expectedService: "imessage"
        )
        expectTargetChanged(sent: sent, output: output, before: part)
    }

    @Test(arguments: [0, 1, 2])
    func stopsWhenTheChatDiffers(part: Int) throws {
        let (sent, output) = try runScript(
            chat: selectedChat(id: "sent.length === \(part) ? \"other\" : \"group\"", service: "\"iMessage\""),
            expectedService: "imessage"
        )
        expectTargetChanged(sent: sent, output: output, before: part)
    }

    /// A live chat with the expected participants. `id` and `service` are JavaScript expressions.
    private func selectedChat(id: String, service: String) -> String {
        """
        {
            id: function () { return \(id); },
            account: function () { return {serviceType: function () { return \(service); }}; },
            participants: function () { return people(["b", "a"]); }
        }
        """
    }

    private func expectTargetChanged(sent: [String], output: JSValue, before part: Int) {
        #expect(sent == Array(["hello", "one", "two"].prefix(part)))
        #expect(!output.forProperty("ok").toBool())
        #expect(output.forProperty("reason").toString() == "target_changed")
        #expect(output.forProperty("phase").toString() == (part == 0 ? "not_started" : "dispatch_started"))
    }

    /// Sends a text and two files to `chat`, a JavaScript object, and returns the parts sent and the script's report.
    private func runScript(chat: String, expectedService: String? = nil) throws -> (sent: [String], output: JSValue) {
        let script = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .appending(path: "rust/abridge_core/src/messages/send.js")
        let context = try #require(JSContext())
        try context.evaluateScript(String(contentsOf: script, encoding: .utf8))
        let service = expectedService.map { ", expected_service:\"\($0)\"" } ?? ""
        let output = try #require(context.evaluateScript("""
        var sent = [];
        function people(handles) {
            return handles.map(function (handle) {return {handle: function () {return handle;}};});
        }
        function Application() {
            return {
                chats: {byId: function () { return \(chat); }},
                send: function (part) {sent.push(part);}
            };
        }
        function Path(path) {return path;}
        function readRequest() {
            return JSON.stringify({
                chat_guid:"group", text:"hello", files:["one", "two"], expected_handles:["a", "b"]\(service)
            });
        }
        JSON.parse(run([]));
        """))
        let sent = try #require(context.objectForKeyedSubscript("sent")?.toArray() as? [String])
        return (sent, output)
    }
}
