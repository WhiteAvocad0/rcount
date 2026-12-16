# Microsoft Store package (MSIX)

RCount Desktop goes to the Microsoft Store as an MSIX package of the same `rcount-desktop.exe` the NSIS installer carries. Microsoft signs the package after certification, so a Store install shows no SmartScreen warning and needs no code-signing certificate of ours.

Status: the packaging has not yet run on Windows. Everything here was checked on macOS only (`node scripts/msix-manifest.mjs`); see [First Windows run](#first-windows-run).

## Files

| Path | What |
|---|---|
| `AppxManifest.xml` | The package manifest, with `{{IDENTITY_NAME}}`, `{{PUBLISHER}}`, `{{PUBLISHER_DISPLAY_NAME}}` and `{{VERSION}}` left to fill in |
| `identity.json` | The three identity values from Partner Center. Holds `PLACEHOLDER` values until the name is reserved |
| `Assets/` | The logos, generated from `../icons/app-icon.svg` by `../scripts/msix-assets.mjs` and committed |
| `Strings/<language>/Resources.resw` | The package description in English and Simplified Chinese |
| `../scripts/msix-manifest.mjs` | Fills the manifest and checks it. Runs on any system |
| `../scripts/msix-assets.mjs` | The list of logo files and sizes, and their generator |
| `../scripts/make-msix.ps1` | Builds the package. Windows only |

## Identity

Reserve the name **RCount Desktop** in [Partner Center](https://partner.microsoft.com/dashboard). The manifest's display name must be a name reserved for the app, spelled the same. Then open the app, go to **Product management → Product identity**, and copy three values into `identity.json`:

| Partner Center | `identity.json` |
|---|---|
| Package/Identity/Name | `identityName` |
| Package/Identity/Publisher (starts with `CN=`) | `publisher` |
| Package/Properties/PublisherDisplayName | `publisherDisplayName` |

Copy them exactly, capitals included. They are not secrets: every installed copy of the app carries them.

## Version

The package version is the `tauri.conf.json` version with `.0` added (`0.1.0` gives `0.1.0.0`). The Store reserves the fourth part, which must be 0.

**The Store rejects a version whose first part is 0**, so `0.1.0.0` cannot be submitted ([package version numbering](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/app-package-requirements#package-version-numbering)). Before the first submission, either release the app as 1.0.0 or build the package with its own version: `make-msix.ps1 -PackageVersion 1.0.0.0`. Each later submission needs a higher version.

## Check (any system)

```
cd desktop
node scripts/msix-manifest.mjs             # well-formed XML, required values, every logo present at its size
node scripts/msix-manifest.mjs --release   # also fails on placeholder identity or a 0.x version
```

It prints the version, the identity and `storeReady` as JSON. It is not Microsoft's schema validation: MakeAppx does that when it packs.

## Build (Windows)

Requirements: the [build requirements](../README.md#build-from-source) and the Windows SDK (`MakeAppx.exe`, `MakePri.exe`, and `SignTool.exe` for `-TestSign`). Visual Studio's "Desktop development with C++" workload includes it.

```
cd desktop
npm ci --ignore-scripts
powershell -ExecutionPolicy Bypass -File scripts\make-msix.ps1 -TestSign
```

Output, in `src-tauri\target\msix\`:

- `RCount-Desktop_<version>_x64-store-unsigned.msix`: the package for Partner Center.
- `RCount-Desktop_<version>_x64-test-signed.msix` and `.cer` (with `-TestSign`): the same package signed with a certificate made on the spot, for installing on a test PC.

While `identity.json` holds placeholders, every name gains `-placeholder-identity`. Such a package installs for testing but can never be submitted.

Other switches: `-SkipBuild` reuses the built exe; `-PackageVersion A.B.C.0`; `-OutDir`.

The package holds `rcount-desktop.exe`, `AppxManifest.xml`, `resources.pri` and `Assets\`. The interface is compiled into the exe, and the WebView2 loader is linked into it statically, so no DLL ships beside it.

CI builds both packages on pushes to `main` and on manual runs of the Desktop workflow, as the artifacts `rcount-desktop-msix-x64-store-unsigned` and `rcount-desktop-msix-x64-test-signed`. It uses no secrets.

## Test by sideloading

An unsigned package does not install; use the test-signed one. Its certificate is self-signed, so Windows must be told to trust it first. In PowerShell **as administrator**:

```powershell
Import-Certificate -FilePath .\RCount-Desktop_<version>_x64-test-signed.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
Add-AppxPackage -Path .\RCount-Desktop_<version>_x64-test-signed.msix
```

Start **RCount Desktop** from the Start menu, connect a camera and read it. Afterwards remove the app and the certificate:

```powershell
Get-AppxPackage -Name <identityName> | Remove-AppxPackage
Get-ChildItem Cert:\LocalMachine\TrustedPeople | Where-Object Subject -eq '<publisher>' | Remove-Item
```

Trust only a certificate from a build you made or from this repository's own CI run. The script deletes the certificate's private key as soon as the package is signed, and the certificate expires after 30 days. The test package and the Store package share one identity, so remove one before installing the other.

Optionally run the Windows App Certification Kit (part of the Windows SDK) on the installed test package before submitting.

## Submit

1. Fill in `identity.json`, settle the [version](#version), and check with `node scripts/msix-manifest.mjs --release`.
2. Build, or download the `store-unsigned` artifact from CI.
3. In Partner Center, start a submission and upload `…-store-unsigned.msix` under **Packages**. Do not sign it: the Store does.
4. Under **Submission options**, Partner Center asks why the app needs `runFullTrust`. Paste the text below.
5. Add a Store listing for English and, if wanted, Simplified Chinese: the package declares `en-US` and `zh-Hans`.

### runFullTrust justification

> RCount Desktop is a classic Win32 desktop application (built with Tauri: a Rust executable that shows its interface in Microsoft Edge WebView2), packaged as MSIX. It is not a UWP app and cannot run in an AppContainer, so it needs runFullTrust to start at all. Its one function is to read the shutter count of a Canon camera connected by USB or over the camera's own Wi-Fi. Over USB it uses the Windows Portable Devices (WPD) COM API, sending read-only PTP commands to the camera, which requires a full-trust desktop process. The app never writes to the camera or its memory card, never connects to the internet (its only network use is a connection to the camera itself, when the user presses Connect), installs no drivers or services, does not run at startup, and does not request elevation. runFullTrust is the only capability it declares. The source code is public under the MIT licence: https://github.com/WhiteAvocad0/rcount

## Requirements and limits

- **Capabilities.** `runFullTrust` only. A full-trust packaged process runs outside the AppContainer, where device capabilities such as `removableStorage` or a USB `DeviceCapability` are not enforced, so WPD needs no declaration. This follows from how packaged desktop apps work; it is confirmed for the unpackaged exe and not yet for the packaged one.
- **WebView2 runtime.** The interface needs the Microsoft Edge WebView2 Runtime, which is part of Windows 11 and is installed on current Windows 10 by Windows Update and Microsoft Edge. An MSIX package cannot install it; the NSIS installer's download step does not exist here. Without the runtime the app cannot create its window: reading the source, it exits at start with no message. The remedy is to install the [Evergreen WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) from Microsoft. Say so in the Store listing's system requirements.
- **Windows versions.** Windows 10 version 1809 (build 17763) or later, x64. Windows 11 on Arm runs the x64 package under emulation; there is no Arm64 package.
- **Storage.** The app keeps the chosen language, in its WebView2 profile, and the random id a camera pairs with over Wi-Fi, in its app data folder. Windows redirects that into the package's own data folder and deletes it when the app is uninstalled.

## Logos

`node scripts/msix-assets.mjs` redraws `Assets/` from `../icons/app-icon.svg` with the pinned Tauri CLI. Two drawings:

- Start tiles, plated icons (`Square44x44Logo.scale-*`, `Square71x71Logo`, `Square150x150Logo`, `Wide310x150Logo`, `Square310x310Logo`): the mark on an opaque square of the icon's dark colour, `#111418`. The manifest's `BackgroundColor` is the same colour, so the tile is one flat dark surface. They are opaque on purpose: on a clear canvas the white R would vanish wherever Windows or the Store shows the image on a light surface.
- Taskbar, Start and search on Windows 11 (`Square44x44Logo.targetsize-*`), and `StoreLogo`: the app icon as drawn, a dark rounded tile with clear corners, the same as the exe's icon.

## First Windows run

Not yet confirmed on Windows:

1. `MakePri` accepts the generated configuration and produces a single `resources.pri` that resolves the logos and `ms-resource:AppDescription`.
2. `MakeAppx pack` accepts the manifest (this is the real schema validation).
3. The test-signed package installs, starts, and reads a camera over WPD from inside the package.
4. The Start menu and taskbar icons look right in light and dark mode.
5. In CI: `New-SelfSignedCertificate` and `Remove-Item -DeleteKey` work under PowerShell 7 on `windows-latest`.
