<#
  Anime Upscale Studio — portable folder & ZIP assembly.

  Usage: ./app/tools/assemble-portable.ps1 -Exe <path> [-Release <new folder>]
#>
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string]$Release = "",
  [string]$Distribution = "",
  [string]$PreviewRuntime = "",
  [string]$SigningCertificateThumbprint = "",
  [string]$TimestampServer = ""
)
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"
if (!$Distribution) { $Distribution = Join-Path $PSScriptRoot "..\..\distribution" }
$Distribution = (Resolve-Path $Distribution).Path
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$Version = (Get-Content -LiteralPath (Join-Path $PSScriptRoot "..\package.json") -Raw | ConvertFrom-Json).version
$BinaryVersion = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
if ($BinaryVersion -notin @($Version, "$Version.0")) {
  throw "Expected Anime Upscale Studio $Version, found '$BinaryVersion' in $Exe"
}
if (!$Release) { $Release = Join-Path $PSScriptRoot "../../release/v$Version" }
$Release = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Release)
if (Test-Path -LiteralPath $Release) { throw "Specify a new release folder: $Release" }
$FinalOut = Join-Path $Release "AnimeUpscaleStudio"
$FinalZip = Join-Path $Release "AnimeUpscaleStudio-v$Version.zip"
$OutputParent = Split-Path -Parent $Release
$FolderName = Split-Path -Leaf $FinalOut
if ($TimestampServer -and !$SigningCertificateThumbprint) { throw "Timestamping requires a signing certificate." }

$BuildId = [Guid]::NewGuid().ToString("N")
$PackageStage = Join-Path $OutputParent ".aus-package-$BuildId"
$Out = Join-Path $PackageStage $FolderName
$Zip = Join-Path $PackageStage (Split-Path -Leaf $FinalZip)

function Remove-StagingDirectory($path) {
  if (Test-Path -LiteralPath $path) {
    $resolved = (Resolve-Path -LiteralPath $path).Path
    if ($resolved -ne $path -or (Split-Path -Leaf $resolved) -ne ".aus-package-$BuildId") {
      throw "Invalid staging directory: $resolved"
    }
    if ((Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint) {
      throw "Staging directory is a reparse point: $resolved"
    }
    if (Get-ChildItem -LiteralPath $resolved -Force -Recurse -Attributes ReparsePoint | Select-Object -First 1) {
      throw "Staging directory contains a reparse point: $resolved"
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
  }
}

try {
$data = Join-Path $Out "data"
$engine = Join-Path $data "components\engine"

foreach ($d in @(
  "components\engine",
  "models\rife",
  "models\custom",
  "runtime",
  "cache",
  "downloads",
  "settings",
  "queue",
  "logs",
  "previews",
  "temp",
  "webview"
)) {
  New-Item -ItemType Directory -Force (Join-Path $data $d) | Out-Null
}

$PackagedExe = Join-Path $Out "AnimeUpscaleStudio.exe"
Copy-Item -LiteralPath $Exe -Destination $PackagedExe
if ($SigningCertificateThumbprint) {
  $certificate = Get-Item -LiteralPath "Cert:\CurrentUser\My\$SigningCertificateThumbprint"
  $signingOptions = @{ FilePath = $PackagedExe; Certificate = $certificate; HashAlgorithm = "SHA256" }
  if ($TimestampServer) { $signingOptions.TimestampServer = $TimestampServer }
  $signature = Set-AuthenticodeSignature @signingOptions
  if ($signature.Status -ne "Valid") { throw "Authenticode signing failed: $($signature.StatusMessage)" }
}

# App-local Visual C++ runtime DLLs required by aji/onnxruntime
foreach ($n in "msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll") {
  Copy-Item (Join-Path $env:WINDIR "System32\$n") $engine -Force
}

$lic = Join-Path $Out "LICENSES"
New-Item -ItemType Directory -Force $lic | Out-Null
Copy-Item (Join-Path $Distribution "*") $Out -Recurse -Force
if ($PreviewRuntime) {
  $previewSource = (Resolve-Path -LiteralPath $PreviewRuntime).Path
  $previewTarget = Join-Path $data "preview-runtime"
  New-Item -ItemType Directory -Path $previewTarget | Out-Null
  foreach ($name in @("aji_encode_d3d11.exe", "studio_d3d11_view.exe", "cudart64_13.dll", "CUDA-LICENSE.txt")) {
    Copy-Item -LiteralPath (Join-Path $previewSource $name) -Destination $previewTarget
  }
}

# Windows PowerShell 5 ignores -Include in combination with -LiteralPath.
$privateFiles = Get-ChildItem -LiteralPath $data -Recurse -Force -File | Where-Object {
  $_.Extension -in @('.engine','.rtxengine','.jitcache','.cache','.log') -or
  $_.Name -in @('settings.json','queue.json','profiles.json','analytics.json') -or
  $_.Name -like 'lan-ca.*' -or $_.FullName.StartsWith((Join-Path $data 'backup-before-v2\'), [StringComparison]::OrdinalIgnoreCase)
}
if ($privateFiles) { throw "Unexpected runtime data in the package: $($privateFiles.Name -join ', ')" }

$checksums = Get-ChildItem -LiteralPath $Out -Recurse -File | Sort-Object FullName | ForEach-Object {
  $relative = $_.FullName.Substring($Out.Length + 1).Replace('\', '/')
  "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $relative"
}
$checksums | Set-Content -LiteralPath (Join-Path $Out "SHA256SUMS.txt") -Encoding UTF8

tar.exe -a -cf $Zip -C $PackageStage $FolderName
if ($LASTEXITCODE -ne 0) { throw "ZIP creation failed: $Zip" }
$update = Join-Path $PackageStage "AnimeUpscaleStudio-v$Version.exe"
Copy-Item -LiteralPath $PackagedExe -Destination $update
@($Zip, $update) | ForEach-Object {
  "$((Get-FileHash -LiteralPath $_).Hash)  $(Split-Path -Leaf $_)"
} | Set-Content -LiteralPath (Join-Path $PackageStage "SHA256SUMS.txt") -Encoding ASCII
[IO.Directory]::Move($PackageStage, $Release)
Write-Host "Assembled Anime Upscale Studio $Version in $Release"
} finally {
  Remove-StagingDirectory $PackageStage
}
