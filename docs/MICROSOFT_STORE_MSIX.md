# Microsoft Store MSIX Guide for DeskBridge (\$0 Free Code Signing)

Distributing DeskBridge through the **Microsoft Store** lets you ship on Windows with **zero code-signing cost (\$0)** and **no Windows Defender SmartScreen warnings** for users who install from the Store:

- **Free individual developer account:** Register at [`https://storedeveloper.microsoft.com`](https://storedeveloper.microsoft.com) using a personal Microsoft Account and ID/selfie verification.
- **Free Microsoft-managed code signing:** You upload an **unsigned** `.msix` package to Microsoft Partner Center. Once certified, Microsoft re-signs the package with its own trusted Store certificate and delivers updates automatically through Windows.
- **Native deep linking & ticket support:** The MSIX manifest automatically registers `deskbridge://join/<code>` and `.deskbridge` session ticket files via `AppxManifest.xml`.

> [!NOTE]
> **Store vs. Direct `.exe` Downloads:** Microsoft Store signing applies only to users installing DeskBridge from the Microsoft Store (`https://apps.microsoft.com/detail/9PJJD5JRWV81` / `ms-windows-store://pdp/?productid=9PJJD5JRWV81` once certified and published). Direct `.exe` downloads hosted on `support.kabronkline.com` (`DeskBridge-Portable-*.exe` / `DeskBridge-Setup-*.exe`) still require Azure Trusted Signing or a commercial CA certificate to remove SmartScreen on direct `.exe` downloads—see [WINDOWS_CODE_SIGNING.md](WINDOWS_CODE_SIGNING.md). Do not link `support.kabronkline.com` to the Store listing URL until the first submission passes certification.

---

## 1. Registered Partner Center Product Identity

The reserved Microsoft Store listing for **DeskBridge Support** uses these exact values (defaulted in [`desktop/scripts/build-msix.mjs`](../desktop/scripts/build-msix.mjs) and synced via GitHub Actions secrets):

- **Reserved App Name (`displayName`):** `DeskBridge Support`
- **`Package/Identity/Name` (`MS_STORE_IDENTITY_NAME`):** `KabronKline.DeskBridgeSupport`
- **`Package/Identity/Publisher` (`MS_STORE_PUBLISHER`):** `CN=2C067164-5F88-4758-90C3-1681DB9B1A67`
- **`Package/Properties/PublisherDisplayName` (`MS_STORE_PUBLISHER_DISPLAY_NAME`):** `Kabron Kline`
- **Package Family Name (PFN):** `KabronKline.DeskBridgeSupport_j8tm7hh1nfwf4`
- **Store ID:** `9PJJD5JRWV81`
- **Store Web URL:** `https://apps.microsoft.com/detail/9PJJD5JRWV81`
- **Store Protocol URL:** `ms-windows-store://pdp/?productid=9PJJD5JRWV81`

---

## 2. Building Locally & in GitHub Actions

In GitHub Actions ([`.github/workflows/release.yml`](../.github/workflows/release.yml)), `build-win` automatically builds the unsigned Store `.msix` + `.msixupload` and uploads them as the **`windows-msix-store`** workflow artifact (kept separate from public GitHub Releases so unsigned Store packages are never published directly to end users).

The 3 Partner Center secrets are configured on `kabronkline/deskbridge`:

```powershell
gh secret set MS_STORE_IDENTITY_NAME          --repo kabronkline/deskbridge
gh secret set MS_STORE_PUBLISHER              --repo kabronkline/deskbridge
gh secret set MS_STORE_PUBLISHER_DISPLAY_NAME --repo kabronkline/deskbridge
```

For local builds on Windows PowerShell, simply run:

```powershell
node desktop/scripts/build-msix.mjs
```

Output packages (built unsigned and verified automatically by [`desktop/scripts/build-msix.mjs`](../desktop/scripts/build-msix.mjs)):
- `desktop\release\DeskBridge-<version>-win-x64.msixupload` *(recommended Partner Center upload archive)*
- `desktop\release\DeskBridge-<version>-win-x64.msix`

> [!IMPORTANT]
> **Do not sign** the `.msix` or `.msixupload` with a self-signed certificate before uploading to Partner Center. Upload the unsigned `.msixupload` (or `.msix`) produced by `node desktop/scripts/build-msix.mjs` or downloaded from the `windows-msix-store` CI artifact.

---

## 3. Pre-Submission Validation & Local Sideload Testing

### A. Windows App Certification Kit (`appcert.exe`)
You can validate the packaged MSIX locally using the Windows SDK App Certification Kit before submitting:

```powershell
& "${env:ProgramFiles(x86)}\Windows Kits\10\App Certification Kit\appcert.exe" test `
  -apptype desktopconverterapp `
  -packagepath "E:\projects\deskbridge\desktop\release\DeskBridge-1.0.0-win-x64.msix" `
  -reportoutputpath "E:\projects\deskbridge\desktop\release\wack-report.xml"
```

### B. Local Sideload Testing (Dev Only)
Windows requires an MSIX package to be signed with a trusted cert to install via `Add-AppxPackage`. For local developer testing on your own PC only, run:

```powershell
powershell -ExecutionPolicy Bypass -File desktop\scripts\test-msix-local.ps1
```

This creates a temporary local self-signed cert in `Cert:\CurrentUser\My`, builds and signs a local test `.msix`, and prints the PowerShell commands to trust the `.cer`, install via `Add-AppxPackage`, test `Start-Process "deskbridge://join/123456"`, and uninstall cleanly. **Never upload that self-signed `.msix` to Partner Center.**

---

## 4. Partner Center Submission & Certification Notes

When submitting to Partner Center, the Store validator will flag the restricted `runFullTrust` capability (required for all Electron desktop apps). Paste the following into **Notes for certification**:

```text
DeskBridge is a consent-first cross-platform remote desktop support client (analogous to TeamViewer QuickSupport) allowing a Guest to share their screen and optionally grant mouse/keyboard control to a verified Technician during a live support session.

Why runFullTrust is required:
1. Packaged as a native Win32 desktop application (`app\DeskBridge.exe`), which requires runFullTrust under Windows Desktop Bridge.
2. Uses standard Win32 SendInput APIs (via UIPI / user-mode session permissions) ONLY while an active support session is explicitly approved by the Guest user.
3. No kernel drivers, no global hooks (SetWindowsHookEx), no privilege elevation, and no background service or startup task is installed unless the user explicitly enables Unattended Standby inside the app.
4. Every session displays an explicit consent prompt showing the Technician's identity, granular permission toggles (remote control, file transfer, clipboard, terminal), and an always-on-top floating HUD with one-click Pause and Disconnect controls.

In-App Purchase & Relay Options (Microsoft Store Consumable Credit Packs):
- DeskBridge is free to install and use across Direct UDP P2P, BYO Cloudflare TURN (1,000 GB/month free on Cloudflare), and Self-Hosted Owner mode (`OWNER_EMAILS`).
- For firewall-blocked sessions using the instance operator's metered relay, the MSIX build supports one-time non-renewing 12-month prepaid relay credit packs via native Microsoft Store In-App Purchase (`Windows.Services.Store.StoreContext` Developer-Managed Consumables verified server-side via Microsoft Store Collections B2B APIs). Credits purchased elsewhere on the same signed-in account sync automatically without directing Store users to external checkouts.

How reviewers can test the app:
1. Launch DeskBridge — it opens directly to the Guest QuickSupport screen (no account required) and the Technician tab (optional Google / Microsoft / Apple sign-in).
2. Clicking "Join Session" with a valid 6-digit support code (or launching via deskbridge://join/<code>) opens the consent approval screen before any screen sharing or remote input begins.
```

> [!TIP]
> **Version Bump Rule:** Every new submission to Microsoft Partner Center must have a strictly higher version than the previous submission (for example `1.0.1`, `1.0.2`, ...). Updating `version` in `desktop/Cargo.toml` or tagging `v2.2.1` in GitHub Actions increments the MSIX version automatically (`2.2.1.0`).

---

## 5. Optional: Fully Automated Microsoft Store Publishing from GitHub Actions (`msstore` CLI)

Microsoft requires the **very first submission** of a new Store product to be uploaded and published once manually through Partner Center. For all subsequent releases (`v1.0.1`, `v1.0.2`, ...), [`.github/workflows/release.yml`](../.github/workflows/release.yml) can automatically submit the new `.msixupload` directly to Microsoft Partner Center using the official **Microsoft Store Developer CLI (`msstore`)**:

1. In **Partner Center → Account settings → User management → Microsoft Entra applications**, link your Microsoft Entra ID tenant, add an App Registration (Service Principal), and assign it the **Manager** role.
2. Set the 4 Partner Center Entra ID secrets on GitHub:
   ```powershell
   gh secret set PARTNER_CENTER_TENANT_ID     --repo kabronkline/deskbridge
   gh secret set PARTNER_CENTER_SELLER_ID     --repo kabronkline/deskbridge
   gh secret set PARTNER_CENTER_CLIENT_ID     --repo kabronkline/deskbridge
   gh secret set PARTNER_CENTER_CLIENT_SECRET --repo kabronkline/deskbridge
   # Optional (defaults to 9PJJD5JRWV81 in release.yml):
   gh secret set MS_STORE_APP_ID              --repo kabronkline/deskbridge --body "9PJJD5JRWV81"
   ```
3. Once those 4 secrets are set, every release tag push (`v*`) or `workflow_dispatch` run with `publish_ms_store=true` automatically uploads `DeskBridge-<version>-win-x64.msixupload` to Store ID `9PJJD5JRWV81` via `msstore publish`. When those secrets are omitted, CI cleanly skips auto-submission and saves the `.msix`/`.msixupload` in the `windows-msix-store` workflow artifact.
