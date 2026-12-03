<#
.SYNOPSIS
  Builds the Microsoft Store (MSIX) package of RCount Desktop. Windows only.

.DESCRIPTION
  Builds the release exe, stages it with the logos and the filled manifest,
  indexes the resources (MakePri) and packs an unsigned .msix (MakeAppx).
  The unsigned package is the one to upload to Partner Center: the Store signs it.

  Needs Node.js, Rust, `npm ci --ignore-scripts` in desktop/, and the Windows
  SDK (MakeAppx.exe, MakePri.exe; SignTool.exe for -TestSign).
  See desktop/msix/README.md.

.PARAMETER SkipBuild
  Reuse src-tauri\target\release\rcount-desktop.exe instead of building it.

.PARAMETER TestSign
  Also write a copy signed with a new self-signed certificate, and that
  certificate (.cer), for installing the package on a test PC.

.PARAMETER PackageVersion
  Package version A.B.C.0, instead of the tauri.conf.json version with ".0" added.

.PARAMETER OutDir
  Where the packages go. Default: src-tauri\target\msix.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\make-msix.ps1 -TestSign
#>
[CmdletBinding()]
param(
  [switch]$SkipBuild,
  [switch]$TestSign,
  [string]$PackageVersion,
  [string]$OutDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$desktop = Split-Path -Parent $PSScriptRoot
$msix = Join-Path $desktop 'msix'
$exe = Join-Path $desktop 'src-tauri\target\release\rcount-desktop.exe'
if (-not $OutDir) { $OutDir = Join-Path $desktop 'src-tauri\target\msix' }

function Invoke-Tool {
  param([string]$File, [string[]]$Arguments)
  & $File @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$File failed with exit code $LASTEXITCODE" }
}

# The newest installed Windows SDK that has the tool, x64 build.
function Find-SdkTool {
  param([string]$Name)
  $roots = @()
  $key = Get-ItemProperty -Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue
  if ($key -and $key.PSObject.Properties['KitsRoot10']) { $roots += $key.KitsRoot10 }
  $roots += (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10')
  foreach ($root in ($roots | Select-Object -Unique)) {
    $bin = Join-Path $root 'bin'
    if (-not (Test-Path $bin)) { continue }
    $versions = Get-ChildItem -Path $bin -Directory |
      Where-Object { $_.Name -match '^10\.\d+\.\d+\.\d+$' } |
      Sort-Object { [version]$_.Name } -Descending
    foreach ($version in $versions) {
      $tool = Join-Path $version.FullName "x64\$Name"
      if (Test-Path $tool) { return $tool }
    }
  }
  throw "$Name not found. Install the Windows SDK (the 'Windows SDK Signing Tools for Desktop Apps' and 'MSIX Packaging Tools' features are enough)."
}

$makeAppx = Find-SdkTool 'makeappx.exe'
$makePri = Find-SdkTool 'makepri.exe'

# 1. The exe. The interface is compiled into it and the WebView2 loader is
#    linked statically, so it is the only program file in the package.
if (-not $SkipBuild) {
  Push-Location $desktop
  try { Invoke-Tool 'npx.cmd' @('tauri', 'build', '--no-bundle', '--', '--locked') } finally { Pop-Location }
}
if (-not (Test-Path $exe)) { throw "$exe not found. Run without -SkipBuild." }

# 2. Stage the package layout.
$stage = Join-Path $OutDir 'stage'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path (Join-Path $stage 'Assets') | Out-Null
Copy-Item $exe $stage
Copy-Item (Join-Path $msix 'Assets\*.png') (Join-Path $stage 'Assets')
Copy-Item -Recurse (Join-Path $msix 'Strings') $stage

$manifest = Join-Path $stage 'AppxManifest.xml'
$manifestArgs = @((Join-Path $PSScriptRoot 'msix-manifest.mjs'), '--out', $manifest)
if ($PackageVersion) { $manifestArgs += @('--package-version', $PackageVersion) }
$json = & node @manifestArgs
if ($LASTEXITCODE -ne 0) { throw 'msix-manifest.mjs rejected the manifest (see the errors above).' }
$info = ($json -join "`n") | ConvertFrom-Json
$null = [xml](Get-Content -Raw -Encoding UTF8 $manifest)

# 3. resources.pri: maps Assets\Name.png to the scale and target-size files,
#    and holds the description in each language. One file, no resource packs.
$priConfig = Join-Path $OutDir 'priconfig.xml'
Invoke-Tool $makePri @('createconfig', '/cf', $priConfig, '/dq', 'en-US', '/pv', '10.0.0', '/o')
$config = [xml](Get-Content -Raw $priConfig)
$packaging = $config.SelectSingleNode('/resources/packaging')
if ($packaging) { $null = $packaging.ParentNode.RemoveChild($packaging) }
$config.Save($priConfig)
Invoke-Tool $makePri @('new', '/pr', $stage, '/cf', $priConfig, '/mn', $manifest, '/of', (Join-Path $stage 'resources.pri'), '/o')
Remove-Item -Recurse -Force (Join-Path $stage 'Strings')

# 4. Pack. MakeAppx validates the manifest against the schema here.
$name = "RCount-Desktop_$($info.version)_x64"
if ($info.placeholderIdentity) { $name += '-placeholder-identity' }
$store = Join-Path $OutDir "$name-store-unsigned.msix"
Invoke-Tool $makeAppx @('pack', '/d', $stage, '/p', $store, '/o')
Write-Host "Store package (unsigned): $store"

# 5. Optional: a copy signed with a throwaway certificate, for sideloading.
if ($TestSign) {
  $signTool = Find-SdkTool 'signtool.exe'
  $signed = Join-Path $OutDir "$name-test-signed.msix"
  $cer = Join-Path $OutDir "$name-test-signed.cer"
  Copy-Item -Force $store $signed
  # The subject must equal the manifest's Publisher exactly. Code signing only,
  # not a certificate authority, valid for 30 days.
  $cert = New-SelfSignedCertificate -Type Custom -Subject $info.publisher `
    -KeyUsage DigitalSignature -KeyAlgorithm RSA -KeyLength 2048 -HashAlgorithm SHA256 `
    -FriendlyName 'RCount Desktop MSIX test signing' -NotAfter (Get-Date).AddDays(30) `
    -CertStoreLocation 'Cert:\CurrentUser\My' `
    -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
  try {
    Invoke-Tool $signTool @('sign', '/fd', 'SHA256', '/s', 'My', '/sha1', $cert.Thumbprint, $signed)
    $null = Export-Certificate -Cert "Cert:\CurrentUser\My\$($cert.Thumbprint)" -FilePath $cer -Type CERT
  } finally {
    # The private key is deleted: nothing else can ever be signed with it.
    Remove-Item -Path "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey
  }
  Write-Host "Test package (self-signed): $signed"
  Write-Host "Its certificate:            $cer"
}

if (-not $info.storeReady) {
  foreach ($blocker in $info.storeBlockers) { Write-Warning "Not for the Store: $blocker" }
}
