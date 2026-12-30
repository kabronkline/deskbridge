# DeskBridge — Mac App Store (MAS) Publishing Guide

This directory contains the entitlements and documentation for publishing the Pure Rust **DeskBridge** macOS app to the **Mac App Store** as a Universal2 (`arm64` + `x86_64`) sandboxed `.pkg`.

## Mac App Store vs Direct Download

| Capability | Mac App Store (Sandboxed) | Direct Download (Developer ID `.dmg`) |
| --- | --- | --- |
| Technician Console (all tabs, live viewer, E2EE, 3 Relay Options, StoreKit 2 prepaid credits, BYO Cloudflare TURN, Owner tab, AI/MCP bridge) | Full (Apple StoreKit 2 Consumables + BYO TURN; zero external checkout links) | Full (Stripe Checkout + BYO TURN) |
| Guest Screen Sharing (view, annotations, chat, file transfer) | Full (Screen Recording permission) | Full |
| Guest Unattended Remote Mouse/Keyboard Injection (`CGEventPost`) | Restricted by macOS App Sandbox | Full (Accessibility permission) |
| Start at Login (`~/Library/LaunchAgents`) | Disabled (App Sandbox) | Supported |
| In-app Self-Updater | Disabled (handled by Mac App Store) | Enabled |
| Local `~/.gemini/config/mcp_config.json` auto-write | Copies `agy` command & JSON (Sandbox) | 1-click auto-write |

Runtime detection in `desktop/src/autostart.rs` (`is_mas_sandboxed()`) activates automatically when running inside App Sandbox (`APP_SANDBOX_CONTAINER_ID`), when `Contents/_MASReceipt/receipt` exists, or when compiled with `--features mac-app-store`.

---

## One-Time Apple Developer & App Store Connect Setup

1. **App Store Connect App Record**:
   - Open your existing DeskBridge app (`com.kabronkline.deskbridge`, Team `7T43UAX458`) in App Store Connect and click **+ Platforms → macOS** to share the same app record (Universal Purchase), **or** create a separate macOS app record and set the `MAS_BUNDLE_ID` GitHub secret.
2. **Certificates (Keychain Access → Export `.p12`)**:
   - **Apple Distribution** (or *3rd Party Mac Developer Application*) certificate for signing `DeskBridge.app`.
   - **Mac Installer Distribution** (or *3rd Party Mac Developer Installer*) certificate for signing the `.pkg` via `productbuild`.
   - You can export both into a single combined `.p12` (`MAS_APP_CSC_LINK`) or two separate `.p12` files (`MAS_APP_CSC_LINK` + `MAS_INSTALLER_CSC_LINK`).
3. **Optional Mac App Store Provisioning Profile**:
   - Create a *Mac App Store* provisioning profile in Apple Developer Portal for your bundle ID and base64-encode it into `MAS_PROVISION_PROFILE_B64`. When provided, `build-mas.sh` embeds `Contents/embedded.provisionprofile` and injects `com.apple.application-identifier` and `com.apple.developer.team-identifier`.
4. **App Store Connect Upload Authentication**:
   - Recommended: App Store Connect API key (`ASC_API_KEY_ID`, `ASC_API_ISSUER_ID`, `ASC_API_KEY_P8`).
   - Fallback: Existing `APPLE_ID` + `APPLE_APP_SPECIFIC_PASSWORD` secrets are used automatically if `ASC_API_KEY_*` secrets are not set.

---

## GitHub Actions Secrets

| Secret | Required | Description |
| --- | --- | --- |
| `MAS_APP_CSC_LINK` | Yes (for upload) | Base64-encoded `.p12` containing *Apple Distribution* / *3rd Party Mac Developer Application* (may also contain installer cert) |
| `MAS_APP_CSC_KEY_PASSWORD` | Yes (for upload) | Password for `MAS_APP_CSC_LINK` |
| `MAS_INSTALLER_CSC_LINK` | If separate | Base64-encoded `.p12` containing *Mac Installer Distribution* / *3rd Party Mac Developer Installer* |
| `MAS_INSTALLER_CSC_KEY_PASSWORD` | If separate | Password for `MAS_INSTALLER_CSC_LINK` |
| `MAS_PROVISION_PROFILE_B64` | Optional | Base64-encoded Mac App Store `.provisionprofile` |
| `MAS_BUNDLE_ID` | Optional | Defaults to `com.kabronkline.deskbridge` |
| `APPLE_TEAM_ID` | Already set | Defaults to `7T43UAX458` |
| `ASC_API_KEY_ID` | Recommended | App Store Connect API Key ID (fallback: `APPLE_ID`) |
| `ASC_API_ISSUER_ID` | Recommended | App Store Connect API Issuer ID |
| `ASC_API_KEY_P8` | Recommended | Contents of `AuthKey_<ID>.p8` (raw PEM or base64) |
| `APPLE_ID` / `APPLE_APP_SPECIFIC_PASSWORD` | Already set | Fallback `altool` auth when API key secrets are absent |

---

## Triggering Builds & Publishing

- **Combined Release (`.github/workflows/release.yml`)**: Push a `v*` tag (or run manually with `publish_mac_app_store=true`). Builds the Universal2 `.pkg` alongside the direct `.dmg`/`.zip` releases. If MAS signing certs are not yet configured, it produces an unsigned verification `.pkg` artifact and succeeds cleanly without blocking direct releases.
- **Dedicated Mac App Store Workflow (`.github/workflows/mac-appstore.yml`)**: Push a `mac-v*` tag or trigger via `workflow_dispatch` (fails loudly if signing certs or upload credentials are missing when `upload_appstore=true`).
- **Local Dry-Run**:
  ```bash
  bash desktop/scripts/build-mas.sh --unsigned --version 2.1.0 --build-number 100
  ```
