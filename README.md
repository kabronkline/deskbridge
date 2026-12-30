# DeskBridge Clients (Windows, macOS & iOS)

Open-source native clients and official signed releases for **[DeskBridge](https://support.kabronkline.com)** — a consent-first, hybrid post-quantum end-to-end encrypted (`DeskBridge-E2EE-v2`) remote desktop support platform.

- **Live Portal:** [https://support.kabronkline.com](https://support.kabronkline.com)
- **Signed Releases & Checksums:** [Releases](https://github.com/kabronkline/deskbridge/releases)
- **Security, E2EE & Verification:** [SECURITY.md](SECURITY.md)

### NAT Relay & Prepaid Credits Model
- **Direct UDP P2P (`STUN`) is always free (`0` credits).**
- When firewall / symmetric NAT traversal requires a relay, Technicians choose any of three modes inside the Console on Windows, macOS, iOS, or Web:
  1. **Option 1 — Prepaid Metered Relay Credits (12-Month Packs):** Non-renewing one-time packs (`10h`, `30h`, `100h`, FIFO oldest-expiring burn, valid 12 months from purchase) purchased via **Apple StoreKit 2** on Mac App Store & iOS, **Microsoft Store IAP** on Windows MSIX, or **Stripe Checkout** on Direct / Web builds — all syncing automatically under one unified email ledger.
  2. **Option 2 — Bring-Your-Own Cloudflare Realtime TURN (Free):** Connect your own Cloudflare account (`1,000 GB/mo` free on Cloudflare) via 1-Click OAuth or Scoped API Token.
  3. **Option 3 — Self-Hosted Instance Owner:** Deploy `deskbridge-server` with `OWNER_EMAILS` configured to access your own instance relay for free and manage credits/TURN via the native **Owner** tab or `/owner`.

---

## Repository Layout

```text
├── .cargo/                 # Shared Cargo config (+crt-static for zero-dependency Windows binaries)
├── desktop/                # Pure Rust native client for Windows & macOS (< 10 MB, zero external runtimes)
│   ├── Cargo.toml          # Rust dependencies & size-optimized release profile
│   ├── src/                # Native UI (egui + softbuffer), E2EE, WebRTC/relay, input, capture, tray, MCP bridge
│   ├── installer.nsi       # Windows NSIS installer script
│   ├── mac/                # Mac App Store entitlements, StoreKit 2 bridge & publishing guide
│   ├── msix/               # Microsoft Store MSIX manifest template
│   └── scripts/            # CI build, MSIX packaging, Mac App Store .pkg & import verification scripts
├── ios/                    # Native SwiftUI universal iPhone/iPad app + ReplayKit Broadcast Extension
├── docs/                   # Windows Authenticode code signing & Microsoft Store MSIX guides
└── .github/workflows/      # Public GitHub-hosted CI & release pipelines (Windows, macOS, MAS, iOS)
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

# Windows Microsoft Store MSIX package (Windows 10/11 + Windows SDK)
node desktop/scripts/build-msix.mjs

# macOS Universal2 Mac App Store dry-run .pkg (macOS)
bash desktop/scripts/build-mas.sh --unsigned --version 2.2.0 --build-number 100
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

- **Desktop (Windows + macOS + Mac App Store + Microsoft Store):** Push a `v*` tag (e.g. `git tag v2.2.0 && git push origin v2.2.0`) or trigger `.github/workflows/release.yml` manually.
- **Mac App Store only:** Push a `mac-v*` tag or run `.github/workflows/mac-appstore.yml`. See [desktop/mac/README.md](desktop/mac/README.md).
- **iOS TestFlight:** Push an `ios-v*` tag or run `.github/workflows/ios-testflight.yml`. See [ios/README.md](ios/README.md).
- **Release build cache:** `.github/workflows/release-cache.yml` keeps Rust release dependency caches warm on `main` (on `Cargo.toml`/`Cargo.lock` changes and twice weekly).

See [docs/WINDOWS_CODE_SIGNING.md](docs/WINDOWS_CODE_SIGNING.md) and [docs/MICROSOFT_STORE_MSIX.md](docs/MICROSOFT_STORE_MSIX.md) for Windows Authenticode & Store publishing setup.
