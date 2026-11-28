@testable import ABridge
import Testing

/// Each harness's setup for `http://127.0.0.1:3020/mcp` and the made-up token `ab_test`.
private let expectedSetups: [(AgentHarness, String)] = [
    (
        .claudeCode,
        "claude mcp add --scope user --transport http abridge http://127.0.0.1:3020/mcp "
            + "--header \"Authorization: Bearer ab_test\""
    ),
    (.codex, "codex mcp add abridge --url http://127.0.0.1:3020/mcp/ab_test"),
    (
        .grok,
        "grok mcp add --scope user --transport http abridge http://127.0.0.1:3020/mcp "
            + "--header \"Authorization: Bearer ab_test\""
    ),
    (.pi, "pi mcp add abridge --url http://127.0.0.1:3020/mcp --header \"Authorization=Bearer ab_test\""),
    (.omp, "/mcp add abridge --scope user --url http://127.0.0.1:3020/mcp --transport http --token ab_test"),
    (.hermes, "hermes mcp add abridge --url http://127.0.0.1:3020/mcp --auth header"),
    (
        .openClaw,
        #"openclaw mcp set abridge '{"url":"http://127.0.0.1:3020/mcp","transport":"streamable-http","#
            + #""headers":{"Authorization":"Bearer ab_test"}}'"#
    ),
    (.antigravity, "agy mcp add abridge http://127.0.0.1:3020/mcp/ab_test"),
]

@Suite("AgentHarness")
struct AgentHarnessTests {
    private let endpoint = "http://127.0.0.1:3020/mcp"
    private let token = "ab_test"

    @Test
    func harnessesAreListedInOrderWithTheirLabels() {
        #expect(AgentHarness.allCases.map(\.label) == [
            "Claude Code", "Codex", "Grok", "Pi", "omp", "Hermes", "OpenClaw", "Antigravity",
        ])
        #expect(expectedSetups.map(\.0) == AgentHarness.allCases)
    }

    @Test(arguments: expectedSetups)
    func setupKeepsEachHarnessShape(harness: AgentHarness, expected: String) {
        #expect(harness.setup(endpoint: endpoint, token: token) == expected)
    }

    @Test
    func notesSayWhereToRunTheSetup() {
        let terminal = "Run it in a terminal. It adds the server for every project."
        for harness in [AgentHarness.claudeCode, .codex, .grok, .pi, .openClaw, .antigravity] {
            #expect(harness.note == terminal)
        }
        #expect(
            AgentHarness.hermes.note
                == "Run it in a terminal. Hermes then asks for the token: paste it from Copy under Authentication."
        )
        #expect(AgentHarness.omp.note == "Type it in omp. It adds the server for every project.")
    }

    @Test
    func displayedSetupShowsThePlaceholderNotTheToken() {
        for harness in AgentHarness.allCases {
            let shown = harness.setup(endpoint: endpoint, token: AgentHarness.tokenPlaceholder)
            #expect(!shown.contains(token))
        }
        let claude = AgentHarness.claudeCode.setup(endpoint: endpoint, token: AgentHarness.tokenPlaceholder)
        #expect(claude.hasSuffix("--header \"Authorization: Bearer <token>\""))
    }
}
