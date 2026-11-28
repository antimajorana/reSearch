# Windows Authenticode Code Signing

This guide explains how reSearch signs Windows release binaries and the NSIS
installer in `.github/workflows/windows-release.yml`, how to prepare the
certificate secrets, and how to verify signed releases locally.

## What gets signed

When signing secrets are configured, the `build` job in
`.github/workflows/windows-release.yml` signs every native executable with
SHA-256 Authenticode and an RFC 3161 SHA-256 timestamp:

1. **Before `makensis` (staged payload binaries):**
   - `re-search-app.exe`
   - `re-search.exe`
   - `core.exe`
2. **After `makensis` (before `smoke-install.ps1` and `SHA256SUMS.txt`):**
   - `reSearch-Setup-Windows-x64.exe`

Signing runs before `packaging/windows/smoke-install.ps1` and checksum
generation so that:

- `smoke-install.ps1` installs and verifies the exact signed binaries.
- `SHA256SUMS.txt` records the digest of the final signed installer.
- When a release tag (`vX.Y.Z`) points to a commit that already passed
  `Windows release` on a `release/windows-*` branch, the `resolve` job reuses
  that exact CI-verified (and signed) artifact instead of rebuilding.

If signing secrets are **not** configured, the workflow logs a notice and
continues cleanly with unsigned binaries so pull requests and forks are never
blocked. Configuring only one of `WINDOWS_CERT_PFX_BASE64` or
`WINDOWS_CERT_PASSWORD` fails the job immediately to prevent accidental
unsigned releases.

## GitHub Actions secrets

Configure these repository secrets under **Settings → Secrets and variables →
Actions**:

| Secret name | Required | Purpose |
| --- | --- | --- |
| `WINDOWS_CERT_PFX_BASE64` | Yes (to sign) | Base64-encoded PKCS#12 (`.pfx` / `.p12`) certificate bundle containing the code-signing certificate, intermediate chain, and private key. |
| `WINDOWS_CERT_PASSWORD` | Yes (to sign) | Password protecting the `.pfx` file. |
| `WINDOWS_TIMESTAMP_URL` | Optional | RFC 3161 timestamp authority URL passed to `signtool.exe /tr`. Defaults to `http://timestamp.digicert.com`. |

During the build, the PFX is decoded only into `$env:RUNNER_TEMP\codesign.pfx`,
never logged, and overwritten with zeros before deletion in an `if: always()`
cleanup step immediately after signing the installer.

## Exporting and encoding a PFX certificate

### From the Windows certificate store (PowerShell)

```powershell
# 1. Find the code-signing certificate thumbprint in CurrentUser\My
Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Format-Table Thumbprint, Subject, NotAfter

# 2. Export with private key and full chain to a temporary PFX
$password = Read-Host 'PFX export password' -AsSecureString
$pfxPath = Join-Path $env:TEMP 'research-codesign.pfx'
Export-PfxCertificate `
  -Cert "Cert:\CurrentUser\My\<THUMBPRINT>" `
  -FilePath $pfxPath `
  -Password $password `
  -ChainOption BuildChain

# 3. Base64-encode without line breaks for WINDOWS_CERT_PFX_BASE64
$b64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes($pfxPath))
Set-Clipboard -Value $b64

# 4. Delete the temporary PFX immediately after saving the GitHub secret
Remove-Item -LiteralPath $pfxPath -Force
```

### From PEM certificate, chain, and key files (OpenSSL)

```bash
openssl pkcs12 -export \
  -out research-codesign.pfx \
  -inkey codesign.key \
  -in codesign.crt \
  -certfile intermediate-chain.crt

base64 -w 0 research-codesign.pfx > research-codesign.pfx.b64
# Copy the single-line base64 string into WINDOWS_CERT_PFX_BASE64, then remove local copies:
rm -f research-codesign.pfx research-codesign.pfx.b64
```

### Key-handling hygiene

- Never commit `.pfx`, `.p12`, `.key`, or `.b64` files to the repository.
- Clear your clipboard after pasting secrets into GitHub.
- Calendar a renewal reminder at least 30 days before certificate expiration.
- Because `resolve` reuses a prior `Windows release` artifact for the same
  commit SHA, if you add signing secrets *after* a `release/windows-*` run
  already succeeded on that commit, delete or expire the unsigned artifact (or
  push a new commit) before tagging so the tag builds a signed installer.

## SmartScreen reputation notes

- **OV (Organization Validation) certificates:** Authenticode removes the
  "Unknown publisher" label immediately, but Microsoft Defender SmartScreen
  still builds reputation per publisher and binary over download volume. Early
  releases signed with a new OV certificate can briefly trigger SmartScreen
  warnings until enough users download the installer.
- **EV (Extended Validation) and cloud signing:** Since June 2023, public CAs
  issue OV and EV code-signing keys on FIPS 140-2 Level 2+ hardware tokens or
  cloud HSMs. Exportable PFX secrets work for CI-hosted HSM/private setups or
  legacy PFX certificates; if migrating to a cloud HSM or **Microsoft Artifact
  Signing (formerly Azure Trusted Signing)**, replace the PFX decode +
  `signtool` step with the provider's CI action while keeping the same
  pre-NSIS and post-NSIS signing points.
- **RFC 3161 timestamping:** Every signature includes a SHA-256 timestamp
  (`/td SHA256 /tr $timestampUrl`). Existing releases stay valid after the
  signing certificate expires as long as the timestamp was applied while the
  certificate was valid.

## Local verification

After downloading `reSearch-Setup-Windows-x64.exe` and `SHA256SUMS.txt` from a
GitHub Release (or installing the app into `%LOCALAPPDATA%\Programs\reSearch`):

### 1. Check the SHA-256 digest

```powershell
Get-FileHash .\reSearch-Setup-Windows-x64.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

### 2. Verify the Authenticode signature with PowerShell

```powershell
Get-AuthenticodeSignature .\reSearch-Setup-Windows-x64.exe |
  Format-List Status, StatusMessage, SignerCertificate, TimeStamperCertificate
```

A properly signed release reports `Status : Valid` and a non-empty
`TimeStamperCertificate`. You can run the same command against the installed
binaries in `%LOCALAPPDATA%\Programs\reSearch`:

```powershell
foreach ($exe in 're-search-app.exe', 're-search.exe', 'core.exe') {
  $p = Join-Path $env:LOCALAPPDATA "Programs\reSearch\$exe"
  $s = Get-AuthenticodeSignature -LiteralPath $p
  "{0}: {1} ({2})" -f $exe, $s.Status, $s.SignerCertificate.Subject
}
```

### 3. Verify full chain with `signtool` (Windows SDK)

```powershell
signtool.exe verify /pa /v .\reSearch-Setup-Windows-x64.exe
```

You can also inspect the **Digital Signatures** tab in Windows Explorer
(**Properties → Digital Signatures → Details**).
