# DeskBridge Security & Transparency

DeskBridge is built around **explicit Guest consent**, **verifiable releases**, and **full source transparency** so anyone receiving or providing remote support knows exactly what software is running on their machine.

---

## 1. Consent-First Architecture

- **Verified Technician Identity:** Technicians must sign in via Google OAuth (`https://support.kabronkline.com/login`) or Microsoft Entra ID OIDC (`https://support.kabronkline.com/login/microsoft`). Every support prompt displays the Technician's verified name and email before any access starts.
- **Explicit Guest Approval:** Remote view, control, file transfer, clipboard sync, voice audio, and annotations never start silently. The Guest explicitly clicks **Allow Support Access** and can toggle individual capabilities on or off live mid-session.
- **Remote Terminal Included in Consent:** Remote shell access (`remoteTerminal`, supporting PowerShell, PowerShell 7, Command Prompt, Git Bash / WSL, and Zsh) is enabled by default upon Guest approval so Technicians or diagnostic assistants can troubleshoot quickly, and can be toggled off live at any moment by the Guest.
- **Always-Visible Control HUD:** While a session is active, an always-on-top floating pill appears on the Guest's screen with one-click **Pause Sharing** and **Stop / Disconnect** buttons.
- **Zero Hidden Persistence:** Standard QuickSupport sessions leave no background service or startup item when closed. Persistent access only runs if a user explicitly enables **Unattended Access** with a 9-digit Device ID + Passcode (which registers a login-item `--standby` entry only while enabled and encrypts the passcode and technician token at rest via OS Keychain / Windows DPAPI).

---

## 2. Zero-Trust Hybrid Post-Quantum End-to-End Encryption (`DeskBridge-E2EE-v2`)

DeskBridge enforces **peer-to-peer Hybrid Post-Quantum End-to-End Encryption (`DeskBridge-E2EE-v2`)** so a compromised Cloudflare Worker, Durable Object relay, database, or future quantum adversary ("harvest now, decrypt later") cannot inspect, tamper with, forge, or silently intercept traffic between Guest and Technician:

- **Hybrid Post-Quantum + Classical Key Exchange (`ML-KEM-1024 + ECDH P-521`):**
  - Both endpoints generate fresh, ephemeral **ECDH P-521** (`secp521r1`, 256-bit classical security) keypairs and 128-bit random nonces per connection epoch.
  - The Guest additionally generates a fresh **NIST FIPS 203 ML-KEM-1024** (Category 5 post-quantum KEM) keypair (`1568`-byte encapsulation key). The Technician encapsulates a 256-bit post-quantum shared secret to the Guest's ML-KEM-1024 key and combines it with the 528-bit ECDH P-521 shared secret (`pqSharedSecret || ecdhP521SharedSecret`).
- **Dual-Layer MITM Protection:**
  - **Zero-Knowledge `#k=` Link PSK:** Direct invite URLs carry a Pre-Shared Key in the URL fragment (`#k=...`), which browsers never transmit over HTTP to Cloudflare. The PSK is mixed directly into HKDF-SHA-512 input keying material and enforced with strict anti-downgrade checks (`PSK_MISMATCH`).
  - **Short Authentication String (SAS):** Every session derives a 4-emoji + 6-character Crockford Base32 SAS code (`XXX-XXX`) from the canonical **SHA-512** handshake transcript (binding both P-521 keys, ML-KEM-1024 public key & ciphertext, nonces, epochs, suite, and session code) so peers entering a 6-digit code manually can visually or verbally confirm no server MITM occurred before clicking **Allow Support Access**.
- **Directional AES-256-GCM & Sliding-Window Anti-Replay:** **HKDF-SHA-512** derives separate `tech-to-guest` and `guest-to-tech` **AES-256-GCM** keys and deterministic monotonic 96-bit IVs (`ivPrefix4 || uint64BE(seq)`), with strict Additional Authenticated Data (AAD) binding `(code, senderRole, epochs, seq)` and a 1024-frame bitmap sliding anti-replay window.
- **All Traffic Protected (Including WebRTC DTLS Fingerprints):** `rtc_offer`, `rtc_answer`, `rtc_ice`, `guest_hello`, `consent_response`, `permissions_update`, `relay_frame`, input events, file transfers, clipboard, diagnostics, remote terminal, and chat all travel encrypted inside `e2ee_frame`.
- **Blind Server Relay & Zero Chat Storage:** The `SessionRoom` Durable Object never stores chat history, caches only public `e2ee_hello` messages ephemerally for active sockets, forwards `e2ee_frame` ciphertext blindly, and rejects unencrypted sensitive commands (`E2EE_REQUIRED`).
- **Unattended Passcode Key Separation (SHA-512):** When connecting via an Unattended Access Device ID + Passcode, DeskBridge derives distinct **SHA-512** keys (`DeskBridge-DeviceAuth-v2` sent to the server vs `DeskBridge-DeviceE2EE-v2` kept client-side) so a server leak never exposes the E2EE key.
- **Cryptographic Consent Proofs (`ECDSA P-521 + SHA-512`):** Legal agreements and consent records are signed client-side with **ECDSA P-521 (SHA-512)** over the canonical **SHA-512** document digest and countersigned server-side with **HMAC-SHA-512**.

---

## 3. Source Code Inspection & Binary Verification

### A. Inspecting Bundled Client Source Code
- DeskBridge is compiled from **Pure Rust** (`desktop/src/`) with **zero external runtime dependencies** (no WebView2, `.NET`, or Electron) and a CPU-rendered UI (`egui_software_backend` + `softbuffer`) so it works on all Windows 10/11, LTSC, and Server installations.
- Every macOS release includes the readable Rust client source inside `DeskBridge.app/Contents/Resources/source/` (accessible directly via the **Source** button inside DeskBridge).
- Full source archives (`DeskBridge-<version>-source.zip` and `DeskBridge-<version>-source.tar.gz`) are published alongside every release at **[https://support.kabronkline.com/security](https://support.kabronkline.com/security)** and `https://github.com/kabronkline/deskbridge/releases`.

### B. Verifying SHA-512 Checksums
Every release includes `SHA512SUMS.txt` (also served at `https://support.kabronkline.com/download/checksums`).

**macOS:**
```bash
shasum -a 512 ~/Downloads/DeskBridge-*.dmg
```

**Windows (PowerShell):**
```powershell
Get-FileHash "$env:USERPROFILE\Downloads\DeskBridge*.exe" -Algorithm SHA512
```

Compare the output against `SHA512SUMS.txt` (note: if you downloaded a session-tagged binary such as `DeskBridge-842915.exe`, its contents are byte-for-byte identical to `DeskBridge-Portable-<version>-win-x64.exe`, so the SHA-512 hash matches!).

### C. SLSA Build Provenance
Automated GitHub Actions builds generate signed SLSA build provenance attestations (`actions/attest-build-provenance`), verifiable with the GitHub CLI:
```bash
gh attestation verify DeskBridge-2.0.0-mac-arm64.dmg --repo kabronkline/deskbridge
```

---

## 4. Code Signing & Notarization

- **macOS (`arm64` Apple Silicon & `x64` Intel `.dmg` and `.zip`):** Signed with **Apple Developer ID** (`Developer ID Application: Kabron Kline (7T43UAX458)`), built with Hardened Runtime (`desktop/mac/entitlements.mac.plist`) and secure Apple timestamps, and **notarized & stapled by Apple** (both `DeskBridge.app` and `.dmg` installers). You can verify any downloaded macOS build locally:
  ```bash
  spctl -a -t open --context context:primary-signature -v ~/Downloads/DeskBridge-*.dmg
  xcrun stapler validate ~/Downloads/DeskBridge-*.dmg
  codesign --verify --deep --strict --verbose=2 /Applications/DeskBridge.app
  ```
- **Windows (`x64` Portable & Setup `.exe`):** **Authenticode signed** via **Microsoft Azure Artifact Signing** (`CN=Kabron Kline`) with **RFC 3161 Microsoft timestamps** (so signatures remain valid indefinitely) and verified via `Get-AuthenticodeSignature` in CI; fallback `.pfx` mode (`WIN_CSC_LINK` + `WIN_CSC_KEY_PASSWORD` with DigiCert RFC 3161 timestamping) is also supported. You can verify any downloaded Windows build locally in PowerShell:
  ```powershell
  Get-AuthenticodeSignature "$env:USERPROFILE\Downloads\DeskBridge*.exe" |
    Format-List Status, SignerCertificate, TimeStamperCertificate
  ```
  See [docs/WINDOWS_CODE_SIGNING.md](docs/WINDOWS_CODE_SIGNING.md) for setup instructions.
- **Automated CI:** The unified release workflow (`.github/workflows/release.yml`) automatically signs, notarizes, staples, and verifies macOS builds and Authenticode-signs + verifies Windows builds whenever signing secrets are configured.
