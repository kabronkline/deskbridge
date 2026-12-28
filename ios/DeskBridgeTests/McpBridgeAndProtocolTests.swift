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

    func testBillingStatusDecodesStripeAndAppleFields() throws {
        let json = """
        {
          "email": "tech@example.com",
          "plan": "pro",
          "isAdmin": false,
          "unlimited": true,
          "monthKey": "2026-12",
          "sessionsUsedThisMonth": 4,
          "monthlyFreeLimit": 10,
          "sessionsRemaining": null,
          "proExpiresAt": 1829850000000,
          "annualPriceUsd": 10.0,
          "billingProvider": "apple",
          "subscriptionStatus": "active",
          "cancelAtPeriodEnd": false,
          "stripeConfigured": true,
          "stripeManagedPayments": true,
          "stripeCustomerPortalAvailable": false,
          "appleProductId": "com.kabronkline.deskbridge.pro.annual",
          "appleAppAccountToken": "11111111-2222-3333-4444-555555555555",
          "receipts": [
            {
              "orderId": "apple_1000001",
              "amount": "9.99",
              "currency": "USD",
              "paidAt": 1798314000000,
              "provider": "apple",
              "invoiceUrl": null
            }
          ]
        }
        """
        let status = try JSONDecoder().decode(TechnicianBillingStatus.self, from: Data(json.utf8))
        XCTAssertEqual(status.billingProvider, "apple")
        XCTAssertEqual(status.subscriptionStatus, "active")
        XCTAssertEqual(status.appleProductId, "com.kabronkline.deskbridge.pro.annual")
        XCTAssertEqual(status.appleAppAccountToken, "11111111-2222-3333-4444-555555555555")
        XCTAssertEqual(status.stripeConfigured, true)
        XCTAssertEqual(status.stripeManagedPayments, true)
        XCTAssertEqual(status.receipts?.first?.provider, "apple")

        let msJson = """
        {
          "email": "win@example.com",
          "plan": "pro",
          "isAdmin": false,
          "unlimited": true,
          "monthKey": "2026-12",
          "sessionsUsedThisMonth": 0,
          "monthlyFreeLimit": 10,
          "sessionsRemaining": null,
          "proExpiresAt": 1829850000000,
          "annualPriceUsd": 10.0,
          "billingProvider": "microsoft",
          "subscriptionStatus": "active",
          "cancelAtPeriodEnd": false,
          "receipts": [
            {
              "orderId": "ms_rec_1",
              "amount": "10.00",
              "currency": "USD",
              "paidAt": 1798314000000,
              "provider": "microsoft"
            }
          ]
        }
        """
        let msStatus = try JSONDecoder().decode(TechnicianBillingStatus.self, from: Data(msJson.utf8))
        XCTAssertEqual(msStatus.billingProvider, "microsoft")
        XCTAssertEqual(msStatus.receipts?.first?.provider, "microsoft")
    }
}
