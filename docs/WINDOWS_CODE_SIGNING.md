# Windows Code Signing Guide for DeskBridge (Unified Mac + Windows Pipeline)

This guide explains how to enable **Windows Authenticode code signing** in [`.github/workflows/release.yml`](../.github/workflows/release.yml) so a single release tag or workflow run from your Windows PC builds and signs **both**:

- **macOS (`macos-latest`):** Developer ID signed, Apple notarized, and stapled `.dmg` + `.zip` (`arm64` & `x64`) — **already configured**
- **Windows (`windows-latest`):** Authenticode signed `deskbridge-input.exe`, `DeskBridge.exe`, `DeskBridge-Portable-*.exe`, and `DeskBridge-Setup-*.exe` (`x64`)

---

## 1. How Mac & Windows Signing Coexist in One Pipeline

The workflow separates macOS and Windows signing secrets across independent runner jobs so Windows and macOS credentials never overwrite or conflict with each other:

| Job | Runner | Purpose | GitHub Repository Secrets Used | Status |
| :--- | :--- | :--- | :--- | :--- |
| `build-mac` | `macos-latest` | Sign, notarize & staple macOS `.app` / `.dmg` / `.zip` | `CSC_LINK`, `CSC_KEY_PASSWORD`, `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`, `APPLE_TEAM_ID` | **Configured** |
| `build-win` (Mode A) | `windows-latest` | Sign `deskbridge-input.exe` + Electron `.exe` installers via Azure Trusted Signing | `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_ENDPOINT`, `AZURE_CODE_SIGNING_ACCOUNT`, `AZURE_CERT_PROFILE`, `AZURE_PUBLISHER_NAME` | Optional |
| `build-win` (Mode B) | `windows-latest` | Sign `deskbridge-input.exe` + Electron `.exe` installers via `.pfx` cert | `WIN_CSC_LINK`, `WIN_CSC_KEY_PASSWORD` | Optional |
| `build-win` (Store MSIX) | `windows-latest` | Package unsigned `.msix` + `.msixupload` (`windows-msix-store` artifact) for free Microsoft Store signing | `MS_STORE_IDENTITY_NAME`, `MS_STORE_PUBLISHER`, `MS_STORE_PUBLISHER_DISPLAY_NAME` | **Configured** |
| `build-win` (Store Auto-Publish) | `windows-latest` | Auto-submit `.msixupload` to Microsoft Partner Center via `msstore` CLI | `PARTNER_CENTER_TENANT_ID`, `PARTNER_CENTER_SELLER_ID`, `PARTNER_CENTER_CLIENT_ID`, `PARTNER_CENTER_CLIENT_SECRET`, optional `MS_STORE_APP_ID` | Optional |
| `publish-release` | `ubuntu-latest` | Publish checksums, source archives, SLSA provenance & binaries directly to `kabronkline/deskbridge` | *(uses built-in `GITHUB_TOKEN`)* | **Configured** |

### Compatibility Details
- `build-mac` reads macOS `CSC_LINK` / `CSC_KEY_PASSWORD`; `build-win` explicitly remaps **only** `WIN_CSC_LINK` → `CSC_LINK` (or uses `-c.win.azureSignOptions.*`) inside the Windows job so your Apple `.p12` is never passed to Windows.
- `electron-builder` on Windows does **not** automatically sign binaries inside `extraResources`. `.github/workflows/release.yml` explicitly signs `desktop/native/win/publish/deskbridge-input.exe` before packaging so Windows Defender SmartScreen trusts both the main app/installer and the Win32 `SendInput` helper.
- After packaging, CI runs `Get-AuthenticodeSignature` on `deskbridge-input.exe` and all `desktop/release/*.exe` outputs and fails the build if any signature status is not `Valid`.

---

## 2. Option 1 (Recommended in 2026): Microsoft Azure Trusted Signing

Since June 2023, industry CA/Browser Forum rules prohibit standard CAs (DigiCert, Sectigo, GlobalSign, SSL.com) from issuing new exportable software `.pfx` files—they normally require physical FIPS USB hardware tokens, which cannot run on GitHub-hosted runners. **Microsoft Azure Trusted Signing** solves this natively in the cloud (around \$9.99/month) and earns immediate SmartScreen reputation.

### Step A — Create Azure Trusted Signing Resources
1. Sign in to the Azure Portal and create a **Trusted Signing Account** (note its **Account Name** and region **Endpoint URI**, e.g. `https://eus.codesigning.azure.net`).
2. Inside the Trusted Signing Account, complete **Identity Validation** (Individual or Organization). Note the exact **Publisher Common Name** shown on the validated identity (you will use this as `AZURE_PUBLISHER_NAME`, e.g. `Kabron Kline`).
3. Under **Certificate profiles → Create**, create a **Public Trust** certificate profile (note its **Certificate Profile Name**).

### Step B — Create an Entra ID App Registration for GitHub Actions
1. In **Microsoft Entra ID → App registrations → New registration**, create an app (e.g. `deskbridge-ci-signer`).
2. Copy the **Directory (tenant) ID** (`AZURE_TENANT_ID`) and **Application (client) ID** (`AZURE_CLIENT_ID`).
3. Go to **Certificates & secrets → New client secret**, create a secret, and copy its **Value** (`AZURE_CLIENT_SECRET`).
4. Return to your **Trusted Signing Account → Access control (IAM) → Add role assignment**, and assign **`Trusted Signing Certificate Profile Signer`** to your `deskbridge-ci-signer` app registration.

### Step C — Upload the 7 `AZURE_*` Secrets From Windows PowerShell
Install/sign in with GitHub CLI (`gh auth login`), then run:

```powershell
gh secret set AZURE_TENANT_ID             --repo kabronkline/deskbridge --env release
gh secret set AZURE_CLIENT_ID             --repo kabronkline/deskbridge --env release
gh secret set AZURE_CLIENT_SECRET         --repo kabronkline/deskbridge --env release
gh secret set AZURE_ENDPOINT              --repo kabronkline/deskbridge --env release   # e.g. https://eus.codesigning.azure.net
gh secret set AZURE_CODE_SIGNING_ACCOUNT  --repo kabronkline/deskbridge --env release
gh secret set AZURE_CERT_PROFILE          --repo kabronkline/deskbridge --env release
gh secret set AZURE_PUBLISHER_NAME        --repo kabronkline/deskbridge --env release   # exact validated CN
```

Once all 7 secrets are set, `build-win` automatically switches to **Mode A (Azure Trusted Signing)** and overrides `win.signtoolOptions=null` at build time—no changes to `desktop/package.json` or macOS signing required.

---

## 3. Option 2: `.pfx` / PKCS#12 Code-Signing Certificate

If you already have an exportable `.pfx` code-signing certificate file on Windows, upload its Base64-encoded contents and password directly to GitHub Actions (`.pfx` mode runs automatically whenever `WIN_CSC_LINK` and `WIN_CSC_KEY_PASSWORD` are set and Azure secrets are absent):

```powershell
$pfxBytes = [IO.File]::ReadAllBytes("C:\path\to\your-windows-signing-cert.pfx")
[Convert]::ToBase64String($pfxBytes) | gh secret set WIN_CSC_LINK --repo kabronkline/deskbridge --env release
gh secret set WIN_CSC_KEY_PASSWORD --repo kabronkline/deskbridge --env release
```

`desktop/package.json` already configures DigiCert RFC 3161 timestamping (`http://timestamp.digicert.com`) under `win.signtoolOptions`.

---

## 3B. Option 3 (\$0 Free): Microsoft Store MSIX Distribution

If you want **$0 Windows code signing** with zero SmartScreen warnings for Microsoft Store users, publish the DeskBridge `.msix` package through a free Microsoft Store individual developer account (`https://storedeveloper.microsoft.com`). Microsoft re-signs the certified `.msix` with its own trusted Store certificate automatically.

See [MICROSOFT_STORE_MSIX.md](MICROSOFT_STORE_MSIX.md) for the full Partner Center setup, `MS_STORE_*` secrets, `node desktop/scripts/build-msix.mjs` build script, local sideload test script, and certification notes.

---

## 4. Local Signing & Verification on Windows (PowerShell)

Prerequisites on your Windows machine:
- Node.js 22+
- .NET 8 SDK (`dotnet --version`)

### Build & Sign Locally With `.pfx`
```powershell
npm install
npm --workspace=@deskbridge/desktop run build:native:win

# Optional: sign deskbridge-input.exe before packaging
& "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.22621.0\x64\signtool.exe" sign `
  /f "C:\path\to\cert.pfx" /p "YOUR_CERT_PASSWORD" `
  /fd sha256 /tr http://timestamp.digicert.com /td sha256 `
  desktop\native\win\publish\deskbridge-input.exe

$env:CSC_LINK = [Convert]::ToBase64String([IO.File]::ReadAllBytes("C:\path\to\cert.pfx"))
$env:CSC_KEY_PASSWORD = "YOUR_CERT_PASSWORD"
npm --workspace=@deskbridge/desktop run package:win
```

### Verify Authenticode Signatures
```powershell
Get-AuthenticodeSignature desktop\native\win\publish\deskbridge-input.exe, desktop\release\*.exe |
  Format-Table Path, Status, @{Label="Signer"; Expression={$_.SignerCertificate.Subject}}, @{Label="Timestamp"; Expression={$_.TimeStamperCertificate.Subject}}

# Or using Windows SDK signtool.exe:
signtool verify /pa /v desktop\release\DeskBridge-Setup-1.0.0-win-x64.exe
```

---

## 5. Cutting a Unified Windows + macOS Release From Windows

1. Pull the latest `main` on Windows:
   ```powershell
   git checkout main
   git pull origin main
   ```
2. Tag and push (or click **Actions → Build & Release DeskBridge Desktop Clients → Run workflow**):
   ```powershell
   git tag v2.2.0
   git push origin v2.2.0
   ```
   GitHub Actions automatically syncs `desktop/Cargo.toml` and `desktop/Info.plist` to `2.2.0`, signs/notarizes macOS builds, signs Windows builds, builds `.msix`/`.msixupload` (and auto-submits to Microsoft Store if `PARTNER_CENTER_*` secrets are set), generates `SHA512SUMS.txt` + source archives + SLSA provenance attestations, and publishes the release directly to `kabronkline/deskbridge` (which feeds `https://support.kabronkline.com/download/*`). To run a safe CI test build without modifying GitHub Releases or submitting to the Store, run `gh workflow run release.yml --ref main -f tag=v2.2.0 -f publish_release=false -f publish_ms_store=false -f publish_mac_app_store=false`.
