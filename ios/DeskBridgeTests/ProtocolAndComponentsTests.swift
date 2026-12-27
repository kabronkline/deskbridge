import UIKit
import XCTest
@testable import DeskBridge

final class ProtocolAndComponentsTests: XCTestCase {
    func testParseJoinInputVariants() {
        let psk = "BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y"

        let bare = CodeUtils.parseJoinInput("842915")
        XCTAssertEqual(bare.code, "842915")
        XCTAssertEqual(bare.formatted, "842-915")
        XCTAssertNil(bare.psk)

        let dashed = CodeUtils.parseJoinInput("842-915")
        XCTAssertEqual(dashed.code, "842915")

        let https = CodeUtils.parseJoinInput("https://support.kabronkline.com/join/842-915#k=\(psk)")
        XCTAssertEqual(https.code, "842915")
        XCTAssertEqual(https.psk, psk)
        XCTAssertEqual(https.serverOverride, "https://support.kabronkline.com")

        let scheme = CodeUtils.parseJoinInput("deskbridge://join/842915?k=\(psk)&t=12345")
        XCTAssertEqual(scheme.code, "842915")
        XCTAssertEqual(scheme.psk, psk)
        XCTAssertNil(scheme.serverOverride)
    }

    func testParseAuthCallbackURL() {
        let url = URL(string: "deskbridge://auth?token=abc.def&state=xyz123")!
        let parsed = CodeUtils.parseAuthCallbackURL(url)
        XCTAssertEqual(parsed?.token, "abc.def")
        XCTAssertEqual(parsed?.state, "xyz123")
    }

    func testWebAuthURLBuilder() throws {
        let googleURL = try GoogleAuthService.buildAuthURL(
            serverURL: "https://support.kabronkline.com/",
            provider: .google,
            state: "state123"
        )
        XCTAssertEqual(googleURL.path, "/login")
        XCTAssertEqual(googleURL.query, "desktop=1&desktop_state=state123")

        let msURL = try GoogleAuthService.buildAuthURL(
            serverURL: "https://support.kabronkline.com",
            provider: .microsoft,
            state: "ms_state_456"
        )
        XCTAssertEqual(msURL.path, "/login/microsoft")
        XCTAssertEqual(msURL.query, "desktop=1&desktop_state=ms_state_456")
    }

    func testAppleSha512Hex() {
        XCTAssertEqual(
            AppleAuthService.sha512Hex("hello"),
            "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043"
        )
    }

    func testAuthMeDecodesAuthProviders() throws {
        let json = """
        {
          "authenticated": false,
          "technician": null,
          "authProviders": {
            "google": true,
            "microsoft": true,
            "apple": false,
            "appleNative": true
          }
        }
        """.data(using: .utf8)!
        let decoded = try JSONDecoder().decode(AuthMeResponse.self, from: json)
        XCTAssertEqual(decoded.authProviders?.google, true)
        XCTAssertEqual(decoded.authProviders?.microsoft, true)
        XCTAssertEqual(decoded.authProviders?.apple, false)
        XCTAssertEqual(decoded.authProviders?.appleNative, true)
    }

    func testWireMessageRoundTripsAndFlattenedPayloads() throws {
        let enc = JSONEncoder()
        let dec = JSONDecoder()

        let fsMsg: WireMessage = .fsListRes(
            requestId: "req-1",
            result: DirListResult(
                path: "/shared",
                parentPath: "/",
                shortcuts: [ShortcutEntry(label: "Home", path: "/shared")],
                entries: [FileEntry(name: "notes.txt", path: "/shared/notes.txt", isDirectory: false, size: 42, modifiedAt: 1000)],
                error: nil
            )
        )
        let fsData = try enc.encode(fsMsg)
        let fsDecoded = try dec.decode(WireMessage.self, from: fsData)
        XCTAssertEqual(fsDecoded, fsMsg)

        let termMsg: WireMessage = .termOutput(
            requestId: "t-1",
            output: TerminalOutput(stdout: "ok\n", stderr: "", exitCode: 0, cwd: "/tmp", shell: "zsh", timedOut: false)
        )
        let termData = try enc.encode(termMsg)
        let termDecoded = try dec.decode(WireMessage.self, from: termData)
        XCTAssertEqual(termDecoded, termMsg)

        let unknownData = Data("{\"type\":\"future_msg_v9\",\"foo\":1}".utf8)
        let unknownDecoded = try dec.decode(WireMessage.self, from: unknownData)
        XCTAssertEqual(unknownDecoded, .unknown("future_msg_v9"))
    }

    func testCanvasCompositorKeyframeAndTilePatch() throws {
        let compositor = CanvasCompositor()

        // Create 8x8 solid blue keyframe JPEG
        let kfRenderer = UIGraphicsImageRenderer(size: CGSize(width: 8, height: 8))
        let kfImg = kfRenderer.image { ctx in
            UIColor.blue.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
        }
        let kfData = try XCTUnwrap(kfImg.jpegData(compressionQuality: 1.0))

        let first = compositor.applyRelayFrame(
            width: 8,
            height: 8,
            nativeWidth: 8,
            nativeHeight: 8,
            hdr: false,
            mime: "image/jpeg",
            dataBase64: kfData.base64EncodedString(),
            tiles: nil
        )
        XCTAssertNotNil(first)

        // Create 4x4 solid red PNG patch for top-left (x: 0, y: 0)
        let tileRenderer = UIGraphicsImageRenderer(size: CGSize(width: 4, height: 4))
        let tileImg = tileRenderer.image { ctx in
            UIColor.red.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        }
        let tileData = try XCTUnwrap(tileImg.pngData())
        let patched = try XCTUnwrap(
            compositor.applyRelayFrame(
                width: 8,
                height: 8,
                nativeWidth: 8,
                nativeHeight: 8,
                hdr: false,
                mime: "tiles",
                dataBase64: "",
                tiles: [RelayTile(x: 0, y: 0, w: 4, h: 4, mime: "image/png", data: tileData.base64EncodedString())]
            )
        )

        // Verify top-left pixel (1,1) is red and bottom-right pixel (6,6) is still blue
        let bytes = try XCTUnwrap(patched.image.dataProvider?.data as Data?)
        let topLeftOff = (1 * patched.image.bytesPerRow) + (1 * 4)
        XCTAssertGreaterThan(bytes[topLeftOff], 180) // R high
        XCTAssertLessThan(bytes[topLeftOff + 2], 60) // B low

        let bottomRightOff = (6 * patched.image.bytesPerRow) + (6 * 4)
        XCTAssertLessThan(bytes[bottomRightOff], 60) // R low
        XCTAssertGreaterThan(bytes[bottomRightOff + 2], 180) // B high
    }

    func testBroadcastBinaryIPCHeaderAndHandshake() throws {
        let token = E2eePeerSession.randomBytes(count: BroadcastSharedConfig.handshakeTokenLength)
        let hs = try XCTUnwrap(BroadcastHandshake.encode(token: token))
        XCTAssertTrue(BroadcastHandshake.decodeAndValidate(from: hs, expectedToken: token))

        var badHs = hs
        badHs[0] ^= 0xFF
        XCTAssertFalse(BroadcastHandshake.decodeAndValidate(from: badHs, expectedToken: token))

        let header = BroadcastFrameHeader(width: 960, height: 540, nativeWidth: 1920, nativeHeight: 1080, payloadLength: 42_000)
        let encoded = header.encode()
        XCTAssertEqual(encoded.count, BroadcastSharedConfig.frameHeaderSize)
        XCTAssertEqual(BroadcastFrameHeader.decode(from: encoded), header)

        var badHeader = encoded
        badHeader[0] = 0
        XCTAssertNil(BroadcastFrameHeader.decode(from: badHeader))
    }

    func testGuestInfoUacFieldsAndWindowsDetection() throws {
        let json = """
        {
          "hostname": "WIN-TEST",
          "platform": "win32",
          "osVersion": "Windows 11",
          "arch": "x64",
          "username": "alice",
          "appVersion": "2.2.0",
          "displays": [],
          "isElevated": false,
          "canElevate": false,
          "isSystem": false,
          "serviceState": "not_installed",
          "activeDesktop": "Default",
          "uacPromptActive": false,
          "uacSecureDesktopEnabled": true,
          "canInteractWithUac": false
        }
        """.data(using: .utf8)!
        var info = try JSONDecoder().decode(GuestInfo.self, from: json)
        XCTAssertTrue(info.isWindowsGuest)
        XCTAssertEqual(info.canElevate, false)
        XCTAssertEqual(info.isSystem, false)
        XCTAssertEqual(info.uacSecureDesktopEnabled, true)
        XCTAssertEqual(info.canInteractWithUac, false)
        XCTAssertEqual(info.serviceState, "not_installed")

        // Verify live DesktopState updates can mutate privilege fields in place
        info.isSystem = true
        info.isElevated = true
        info.serviceState = "running"
        info.canInteractWithUac = true
        info.uacSecureDesktopEnabled = true
        info.activeDesktop = "Winlogon"
        XCTAssertEqual(info.isSystem, true)
        XCTAssertEqual(info.serviceState, "running")
        XCTAssertEqual(info.canInteractWithUac, true)
        XCTAssertEqual(info.activeDesktop, "Winlogon")
    }
}
