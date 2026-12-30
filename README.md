# DeskBridge Clients (Windows, macOS & iOS)

Open-source native desktop clients and official signed releases for **[DeskBridge](https://support.kabronkline.com)** — a consent-first, hybrid post-quantum end-to-end encrypted (`DeskBridge-E2EE-v2`) Windows & macOS remote desktop support platform.

- **Guest Portal & Direct Downloads:** [https://support.kabronkline.com](https://support.kabronkline.com)
- **Signed Releases & Checksums:** [Releases](https://github.com/kabronkline/deskbridge/releases)
- **Security, E2EE & Verification:** [SECURITY.md](SECURITY.md)

### Free Open-Source Relay & Access Model
- **Direct Website Distribution Only:** Windows (Portable QuickSupport & System Service Installer with full UAC Secure Desktop parity) and macOS (Developer ID signed & notarized `.dmg`/`.zip`) are downloaded directly from the portal or GitHub Releases — no app store sandboxing or monetization gates.
- **Direct UDP P2P (`STUN`) is always free.** When strict NAT traversal requires a relay:
  1. **Self-Hosted Instance Owner Relay:** Deploy `deskbridge-server` with `OWNER_EMAILS` configured to use your own instance Cloudflare TURN relay cleanly (`OWNER_CF_TURN_*` or DB config).
  2. **Bring-Your-Own Cloudflare Realtime TURN (Free):** Connect any technician's own free Cloudflare account (`1,000 GB/mo` free on Cloudflare) via 1-Click OAuth or Scoped API Token.
- **Technician Identity Allowlist:** Instance owners can register authorized Technician email addresses directly in the **Owner** tab (Desktop/iOS) or `/owner` (Web), letting those identities sign in through Google, Microsoft, Sign in with Apple, or Dedicated DeskBridge Account.

---

## Repository Layout

```text
├── .cargo/                 # Shared Cargo config (+crt-static for zero-dependency Windows binaries)
├── desktop/                # Pure Rust native client for Windows & macOS (< 10 MB, zero external runtimes)
│   ├── Cargo.toml          # Rust dependencies & size-optimized release profile
│   ├── src/                # Native UI (egui + softbuffer), E2EE, WebRTC/relay, input, capture, tray, MCP bridge
│   ├── installer.nsi       # Windows NSIS installer script
│   ├── mac/                # macOS Developer ID entitlements
│   └── scripts/            # CI build & Windows import verification scripts
├── ios/                    # Native SwiftUI universal iPhone/iPad Technician app + ReplayKit Extension (TestFlight)
├── docs/                   # Windows Authenticode code signing guide
└── .github/workflows/      # Public GitHub-hosted CI & release pipelines (Windows, macOS, iOS TestFlight)
```

---

## Building Locally

### Desktop (Windows & macOS — Pure Rust)

Requires Rust (`stable`). On Windows, also requires Visual Studio C++ Build Tools (MSVC); `.cargo/config.toml` statically links the CRT so `DeskBridge.exe` has zero runtime dependencies.

```bash
# Run unit & E2EE interop tests
cargo test --manifest-path desktop/Cargo.toml

# Build release binary
cargo build --manifest-path desktop/Cargo.toml --release
```

### iOS & iPadOS (SwiftUI)

Requires Xcode (iOS 16+ deployment target) and [XcodeGen](https://github.com/yonaskolb/XcodeGen). See [ios/README.md](ios/README.md) for signing, App Groups, and simulator test instructions.

```bash
cd ios && xcodegen generate
open DeskBridge.xcodeproj
```

---

## Automated Releases (GitHub Actions)

All builds run on standard GitHub-hosted runners (`windows-latest`, `macos-latest`, `macos-15`, `ubuntu-latest`) and publish signed artifacts, SHA-512 checksums, source archives, and SLSA build provenance directly to this repository's Releases:

- **Desktop (Direct Windows + macOS):** Push a `v*` tag (e.g. `git tag v2.2.2 && git push origin v2.2.2`) or trigger `.github/workflows/release.yml` manually.
- **iOS TestFlight:** Push an `ios-v*` tag or run `.github/workflows/ios-testflight.yml`. See [ios/README.md](ios/README.md).
- **Release build cache:** `.github/workflows/release-cache.yml` keeps Rust release dependency caches warm on `main` (on `Cargo.toml`/`Cargo.lock` changes and twice weekly).

See [docs/WINDOWS_CODE_SIGNING.md](docs/WINDOWS_CODE_SIGNING.md) for Windows Authenticode setup.
