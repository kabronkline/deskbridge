# DeskBridge for iOS & iPadOS

Native SwiftUI universal app for **iPhone** and **iPad** supporting both:
- **Technician Mode**: Sign in with Apple (native `ASAuthorizationAppleIDProvider`), Google Sign-In, or Microsoft Entra ID (`ASWebAuthenticationSession`), ECDSA P-521 (SHA-512) legal consent signing, session code/invite/QR generation (with optional `#k=` Security Key), unattended 9-digit device reconnect, and a full hybrid post-quantum E2EE (`ML-KEM-1024 + ECDH P-521 + HKDF-SHA-512 + AES-256-GCM`) remote viewer (Trackpad & Direct Touch modes, pinch-to-zoom, iPadOS hardware trackpad/mouse hover, annotations/laser, keyboard + modifiers + special actions, chat, clipboard sync, file manager, diagnostics & process viewer, and remote terminal).
- **Guest Mode (Get Support)**: Zero-login 6-digit code entry, Paste Invite, or QR scan, explicit consent screen with SAS emoji verification, **full system-wide screen sharing** via ReplayKit Broadcast Upload Extension (`DeskBridgeBroadcast`), **floating Picture-in-Picture (PiP) visual guidance HUD** showing live Technician `"TAP HERE"` markers and instructions over iOS Settings & other apps, local notification banners when backgrounded, optional **In-App Guided Web Browser** tab where Technician clicks/scrolls/typing interact directly with web pages, iOS device diagnostics, clipboard sync, and sandboxed shared files (`Documents/DeskBridgeShared/`).

> **Note on iOS Remote Control**: Apple iOS/iPadOS sandboxing blocks all third-party apps from injecting system-wide touch events into Settings or other apps. DeskBridge provides full system-wide screen **viewing** plus **Guided Remote Assistance** (floating PiP `"TAP HERE"` pointer + annotations + chat notifications + optional interactive In-App Web co-browser).

---

## Project Setup & Build

Requires Xcode (iOS 16+ deployment target) and [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```bash
# Regenerate AppIcon (opaque 1024x1024 RGB PNG) if needed
node ios/scripts/generate-ios-icon.mjs

# Generate DeskBridge.xcodeproj
cd ios && xcodegen generate

# Open in Xcode
open DeskBridge.xcodeproj
```

## Signing & App Groups (Team `7T43UAX458`)

Both targets share the App Group `group.com.kabronkline.deskbridge` for authenticated loopback IPC metadata and live quality settings:
- **App**: `com.kabronkline.deskbridge` (`DeskBridge/DeskBridge.entitlements`, includes `com.apple.developer.applesignin`)
- **Broadcast Upload Extension**: `com.kabronkline.deskbridge.broadcast` (`DeskBridgeBroadcast/DeskBridgeBroadcast.entitlements`)

When building for a physical iPhone/iPad or TestFlight, ensure the App Group `group.com.kabronkline.deskbridge` is registered in the Apple Developer Portal and attached to both Bundle IDs, and **Sign in with Apple** is enabled on `com.kabronkline.deskbridge`.

## Authentication Providers (Cloudflare Worker)

- **Google** (`/login?desktop=1`) — configured via `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET`.
- **Microsoft Entra ID** (`/login/microsoft?desktop=1`) — configured via `MICROSOFT_CLIENT_ID` / `MICROSOFT_CLIENT_SECRET` (optional `MICROSOFT_TENANT_ID`).
- **Sign in with Apple (Native iOS/iPadOS)** (`POST /api/auth/apple`) — verifies Apple RS256 ID tokens against `https://appleid.apple.com/auth/keys` + SHA-512 nonce for `APPLE_BUNDLE_ID` (`com.kabronkline.deskbridge`). Requires **no** Apple private key secret.
- **Sign in with Apple (Web/Desktop, optional)** (`/login/apple`) — enabled automatically when `APPLE_CLIENT_ID` (Services ID), `APPLE_TEAM_ID`, `APPLE_KEY_ID`, and `APPLE_PRIVATE_KEY` (`.p8` PEM secret) are set.

## CI & TestFlight Pipeline

GitHub Actions workflow [ios-testflight.yml](../.github/workflows/ios-testflight.yml):
- Runs `xcodegen generate` and unit tests on PRs/pushes touching `ios/**`.
- On `ios-v*` tags or manual `workflow_dispatch`, archives with `ExportOptions-AppStore.plist` and uploads to TestFlight.
- Uses `IOS_DIST_CSC_LINK` / `IOS_DIST_CSC_KEY_PASSWORD` (or falls back to `MAS_APP_CSC_LINK` / `MAS_APP_CSC_KEY_PASSWORD`) plus `ASC_API_KEY_ID`, `ASC_API_ISSUER_ID`, and `ASC_API_KEY_P8` secrets to archive and upload on GitHub-hosted `macos-15` runners.

## Running Unit Tests

```bash
xcodebuild test \
  -project ios/DeskBridge.xcodeproj \
  -scheme DeskBridge \
  -destination 'platform=iOS Simulator,name=iPhone 18 Pro' \
  CODE_SIGNING_ALLOWED=NO
```
