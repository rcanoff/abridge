import Foundation
import JavaScriptCore
import Testing

/// Execute the production script in an isolated JS engine, with no Apple Events or file access.
struct MessagesAudienceTests {
    /// No `expected_service`: the mock has no account, so reading it would fail the send.
    @Test func sendsEveryPartToTheExpectedPeople() throws {
        let (sent, output) = try runScript(chat: groupChat(participants: #"people(["b", "a"])"#))
        #expect(sent == ["hello", "one", "two"])
        #expect(output.forProperty("ok").toBool())
    }

    /// 0 is a group that never matched; 1 and 2 change it before the first and second file.
    @Test(arguments: [0, 1, 2], [#"["b", "a", "new"]"#, #"["b"]"#, #"["b", "new"]"#, "[]"])
    func reportsChangedParticipants(part: Int, live: String) throws {
        let (sent, output) = try runScript(
            chat: groupChat(participants: #"people(sent.length === \#(part) ? \#(live) : ["b", "a"])"#)
        )
        expectStopped(sent: sent, output: output, before: part, reason: "participants_changed")
    }

    /// Missing or malformed people stop the send, but do not prove that the group changed.
    @Test(arguments: [0, 1], [
        "null", "undefined", "{}", #""ab""#,
        #"people(["a", "   "])"#,
        #"people(["a", null])"#, #"people(["a", undefined])"#, #"people(["a", ""])"#, #"people(["a", 5])"#,
    ])
    func doesNotReportMalformedParticipantsAsChanged(part: Int, live: String) throws {
        let (sent, output) = try runScript(
            chat: groupChat(participants: #"sent.length === \#(part) ? \#(live) : people(["b", "a"])"#)
        )
        expectStopped(sent: sent, output: output, before: part, reason: "target_changed")
    }

    /// The list itself, then one person's handle, cannot be read.
    @Test(arguments: [0, 1], ["fail()", #"people(["a"]).concat([{handle: fail}])"#])
    func doesNotReportAFrameworkErrorAsAChange(part: Int, live: String) throws {
        let (sent, output) = try runScript(
            chat: groupChat(participants: #"sent.length === \#(part) ? \#(live) : people(["b", "a"])"#)
        )
        expectStopped(sent: sent, output: output, before: part, reason: nil)
        #expect(output.forProperty("number").toInt32() == -1728)
    }

    /// A bare recipient has no participant list, so another handle is another target.
    @Test func reportsADifferentRecipientAsATargetChange() throws {
        let (sent, output) = try runScript(chat: #"people(["new"])[0]"#, recipient: "a")
        expectStopped(sent: sent, output: output, before: 0, reason: "target_changed")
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
        expectStopped(sent: sent, output: output, before: part, reason: "target_changed")
    }

    @Test(arguments: [0, 1, 2], [false, true])
    func stopsWhenTheChatDiffers(part: Int, selected: Bool) throws {
        let (sent, output) = try runScript(
            chat: selectedChat(id: "sent.length === \(part) ? \"other\" : \"group\"", service: "\"iMessage\""),
            expectedService: selected ? "imessage" : nil
        )
        expectStopped(sent: sent, output: output, before: part, reason: "target_changed")
    }

    /// A live group on no readable service. `participants` is a JavaScript expression.
    private func groupChat(participants: String) -> String {
        """
        {
            id: function () { return "group"; },
            participants: function () { return \(participants); }
        }
        """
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

    private func expectStopped(
        sent: [String],
        output: JSValue,
        before part: Int,
        reason: String?,
        sourceLocation: SourceLocation = #_sourceLocation
    ) {
        #expect(sent == Array(["hello", "one", "two"].prefix(part)), sourceLocation: sourceLocation)
        #expect(output.forProperty("ok").toBool() == false, sourceLocation: sourceLocation)
        #expect(output.forProperty("sent").toInt32() == Int32(part), sourceLocation: sourceLocation)
        let phase = part == 0 ? "not_started" : "dispatch_started"
        #expect(output.forProperty("phase").toString() == phase, sourceLocation: sourceLocation)
        let reported = output.forProperty("reason")
        #expect((reported?.isString == true ? reported?.toString() : nil) == reason, sourceLocation: sourceLocation)
    }

    /// Sends a text and two files to `chat`, a JavaScript object, and returns the parts sent and the script's report.
    /// With `recipient`, the request names that handle and `chat` is the participant Messages resolves for it.
    private func runScript(
        chat: String,
        expectedService: String? = nil,
        recipient: String? = nil
    ) throws -> (sent: [String], output: JSValue) {
        let script = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .appending(path: "rust/abridge_core/src/messages/send.js")
        let context = try #require(JSContext())
        try context.evaluateScript(String(contentsOf: script, encoding: .utf8))
        let service = expectedService.map { ", expected_service:\"\($0)\"" } ?? ""
        let target = recipient.map { "to:\"\($0)\", service:\"imessage\", expected_handles:[\"\($0)\"]" }
            ?? "chat_guid:\"group\", expected_handles:[\"a\", \"b\"]"
        let output = try #require(context.evaluateScript("""
        var sent = [];
        function people(handles) {
            return handles.map(function (handle) {return {handle: function () {return handle;}};});
        }
        function fail() {
            var error = new Error("participants_changed");
            error.errorNumber = -1728;
            throw error;
        }
        function resolve() { return \(chat); }
        function Application() {
            return {
                chats: {byId: resolve},
                accounts: function () {
                    return [{
                        serviceType: function () { return "iMessage"; },
                        enabled: function () { return true; },
                        participants: {byName: resolve}
                    }];
                },
                send: function (part) {sent.push(part);}
            };
        }
        function Path(path) {return path;}
        function readRequest() {
            return JSON.stringify({
                \(target), text:"hello", files:["one", "two"]\(service)
            });
        }
        JSON.parse(run([]));
        """))
        let sent = try #require(context.objectForKeyedSubscript("sent")?.toArray() as? [String])
        return (sent, output)
    }
}
