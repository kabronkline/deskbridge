import XCTest
@testable import DeskBridge

final class McpBridgeAndProtocolTests: XCTestCase {
    func testMcpRpcWireRoundTrip() throws {
        let reqJson = #"{"type":"mcp_rpc_req","requestId":"r1","tool":"get_uac_status","args":{"include_screenshot":true},"timeoutMs":25000,"approvalTimeoutMs":45000}"#
        let decoded = try JSONDecoder().decode(WireMessage.self, from: Data(reqJson.utf8))
        guard case .mcpRpcReq(let reqId, let tool, let args, let tMs, let aMs) = decoded else {
            return XCTFail("Expected mcpRpcReq")
        }
        XCTAssertEqual(reqId, "r1")
        XCTAssertEqual(tool, "get_uac_status")
        XCTAssertEqual(args["include_screenshot"]?.boolValue, true)
        XCTAssertEqual(tMs, 25000)
        XCTAssertEqual(aMs, 45000)

        let res = WireMessage.mcpRpcRes(
            requestId: "r1",
            ok: true,
            result: .object(["uacPromptActive": .bool(false)]),
            error: nil,
            code: nil
        )
        let data = try JSONEncoder().encode(res)
        let str = String(decoding: data, as: UTF8.self)
        XCTAssertTrue(str.contains(#""type":"mcp_rpc_res""#))
        XCTAssertTrue(str.contains(#""requestId":"r1""#))
    }

    func testDesktopStateAndRegistryDecode() throws {
        let desktopJson = #"{"type":"desktop_state","activeDesktop":"Winlogon","uacPromptActive":true,"canInteractWithUac":true,"isSystem":true,"isElevated":true,"serviceState":"running","activeConsoleUser":"alice"}"#
        let decoded = try JSONDecoder().decode(WireMessage.self, from: Data(desktopJson.utf8))
        guard case .desktopState(let snap) = decoded else {
            return XCTFail("Expected desktopState")
        }
        XCTAssertEqual(snap.activeDesktop, "Winlogon")
        XCTAssertTrue(snap.uacPromptActive)
        XCTAssertTrue(snap.canInteractWithUac)
        XCTAssertEqual(snap.activeConsoleUser, "alice")

        let regReq = WireMessage.regReadReq(requestId: "rg1", payload: [
            "hive": .string("HKLM"),
            "path": .string("SOFTWARE\\Test"),
        ])
        let regData = try JSONEncoder().encode(regReq)
        let regObj = try JSONSerialization.jsonObject(with: regData) as? [String: Any]
        XCTAssertEqual(regObj?["type"] as? String, "reg_read_req")
        XCTAssertEqual(regObj?["hive"] as? String, "HKLM")
    }

    func testReadOnlyClassificationAndJsonOutputParsing() {
        XCTAssertTrue(TechnicianMcpHelpers.isReadOnlyTool(tool: "get_session_details", args: .object([:])))
        XCTAssertTrue(TechnicianMcpHelpers.isReadOnlyTool(tool: "read_registry", args: .object([:])))
        XCTAssertTrue(TechnicianMcpHelpers.isReadOnlyTool(tool: "get_uac_status", args: .object([:])))
        XCTAssertTrue(TechnicianMcpHelpers.isReadOnlyTool(tool: "run_playbook", args: .object(["readOnly": .bool(true)])))
        XCTAssertFalse(TechnicianMcpHelpers.isReadOnlyTool(tool: "write_registry", args: .object([:])))
        XCTAssertFalse(TechnicianMcpHelpers.isReadOnlyTool(tool: "respond_uac_prompt", args: .object([:])))

        let wrapped = "noise\n---DESKBRIDGE_JSON_START---\n{\"ok\":true,\"count\":3}\n---DESKBRIDGE_JSON_END---\ntrail"
        let parsed = TechnicianMcpHelpers.parseDeskBridgeJsonOutput(wrapped)
        XCTAssertEqual(parsed["ok"]?.boolValue, true)
        XCTAssertEqual(parsed["count"]?.intValue, 3)

        let raw = TechnicianMcpHelpers.parseDeskBridgeJsonOutput("plain text")
        XCTAssertEqual(raw["rawOutput"]?.stringValue, "plain text")
    }

    func testTurnStatusDecodesCloudflareTurnFields() throws {
        let json = """
        {
          "configured": true,
          "source": "cloudflare_oauth",
          "cloudflareAccountId": "b8df55f1c514a38b3bc1cff73d3535f8",
          "cloudflareAccountName": "Personal Cloud",
          "turnKeyId": "tk-99887766",
          "turnKeyName": "DeskBridge Auto",
          "oauthAvailable": true,
          "scopedTokenTemplateUrl": "https://dash.cloudflare.com/?to=/:account/api-tokens",
          "oauthAuthorizeUrl": "https://support.kabronkline.com/api/turn/cloudflare/oauth/start?return_to=desktop",
          "updatedAt": 1798314000000,
          "lastVerifiedAt": 1798314005000,
          "lastError": null
        }
        """
        let status = try JSONDecoder().decode(TechnicianTurnStatus.self, from: Data(json.utf8))
        XCTAssertTrue(status.configured)
        XCTAssertEqual(status.source, "cloudflare_oauth")
        XCTAssertEqual(status.turnKeyId, "tk-99887766")
        XCTAssertTrue(status.oauthAvailable)
    }

    func testRelayStatusOwnerOverviewAndRelayWireMessages() throws {
        let relayJson = """
        {
          "isOwner": true,
          "preferredMode": "auto",
          "effectiveMode": "owner_free",
          "ready": true,
          "directP2pFree": true,
          "ownerRelayConfigured": true,
          "ownerRelaySource": "env_secrets",
          "ownerRelayKeyId": "tk-owner-1",
          "turnStatus": {
            "configured": false,
            "source": "none",
            "cloudflareAccountId": null,
            "cloudflareAccountName": null,
            "turnKeyId": null,
            "turnKeyName": null,
            "oauthAvailable": true,
            "scopedTokenTemplateUrl": "",
            "oauthAuthorizeUrl": null,
            "updatedAt": null,
            "lastVerifiedAt": null,
            "lastError": null
          }
        }
        """
        let rs = try JSONDecoder().decode(TechnicianRelayStatus.self, from: Data(relayJson.utf8))
        XCTAssertTrue(rs.isOwner)
        XCTAssertEqual(rs.effectiveMode, "owner_free")
        XCTAssertEqual(rs.ownerRelayKeyId, "tk-owner-1")

        let ovJson = """
        {
          "ownerEmails": ["kabronkline@gmail.com"],
          "sessionsTotal": 12,
          "sessionsActive": 2,
          "devicesTotal": 4,
          "devicesOnline": 3,
          "technicianCount": 5,
          "ownerRelayConfigured": true,
          "ownerRelaySource": "instance_config",
          "technicians": [],
          "authorizedTechnicians": [
            { "email": "tech@example.com", "note": "Support seat", "addedByEmail": "kabronkline@gmail.com", "createdAt": 1700000000000 }
          ]
        }
        """
        let ov = try JSONDecoder().decode(OwnerOverviewStats.self, from: Data(ovJson.utf8))
        XCTAssertEqual(ov.authorizedTechnicians?.first?.email, "tech@example.com")

        let modeData = try JSONEncoder().encode(WireMessage.relayMode(active: true, transport: "ws"))
        let modeStr = String(decoding: modeData, as: UTF8.self)
        XCTAssertTrue(modeStr.contains(#""type":"relay_mode""#))
        XCTAssertTrue(modeStr.contains(#""transport":"ws""#))

        let statusJson = #"{"type":"relay_status","active":true,"policy":"owner_free","usedSeconds":90}"#
        let decodedStatus = try JSONDecoder().decode(WireMessage.self, from: Data(statusJson.utf8))
        guard case .relayStatus(let active, let policy, let used, _, _, _, _) = decodedStatus else {
            return XCTFail("Expected relayStatus")
        }
        XCTAssertTrue(active)
        XCTAssertEqual(policy, "owner_free")
        XCTAssertEqual(used, 90)
    }
}
