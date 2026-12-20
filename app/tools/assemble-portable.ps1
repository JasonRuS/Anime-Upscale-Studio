<#
  Anime Upscale Studio — portable folder & ZIP assembly.

  Usage:
    powershell -ExecutionPolicy Bypass -File app\tools\assemble-portable.ps1 -Variant Full  -Exe <path> -Out <dir> [-Zip <zipPath>]
    powershell -ExecutionPolicy Bypass -File app\tools\assemble-portable.ps1 -Variant Light -Exe <path> -Out <dir> [-Zip <zipPath>]
#>
param(
  [ValidateSet("Full", "Light")][string]$Variant = "Full",
  [Parameter(Mandatory = $true)][string]$Exe,
  [Parameter(Mandatory = $true)][string]$Out,
  [string]$Zip = "",
  [string]$Downloads = "",
  [string]$Distribution = "",
  [string]$Work = [IO.Path]::GetTempPath(),
  [string]$PreviewRuntime = "",
  [string]$SigningCertificateThumbprint = "",
  [string]$TimestampServer = ""
)
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"
if (!$Downloads) { $Downloads = Join-Path $PSScriptRoot "..\..\_downloads" }
if (!$Distribution) { $Distribution = Join-Path $PSScriptRoot "..\..\distribution" }
$Downloads = (Resolve-Path $Downloads).Path
$Distribution = (Resolve-Path $Distribution).Path
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$Version = (Get-Content -LiteralPath (Join-Path $PSScriptRoot "..\package.json") -Raw | ConvertFrom-Json).version
$BinaryVersion = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
if ($BinaryVersion -notin @($Version, "$Version.0")) {
  throw "Expected Anime Upscale Studio $Version, found '$BinaryVersion' in $Exe"
}
$FinalOut = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$FinalZip = if ($Zip) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Zip) } else { "" }
$OutputParent = Split-Path -Parent $FinalOut
$FolderName = Split-Path -Leaf $FinalOut
if (!$OutputParent -or !$FolderName -or (Test-Path -LiteralPath $FinalOut)) {
  throw "Specify a new output directory: $FinalOut"
}
if ($FinalZip -and (([IO.Path]::GetExtension($FinalZip) -ne ".zip") -or (Test-Path -LiteralPath $FinalZip))) {
  throw "Specify a new .zip file: $FinalZip"
}
if ($FinalZip -and $FinalZip.StartsWith($FinalOut + "\", [StringComparison]::OrdinalIgnoreCase)) {
  throw "The ZIP must be outside the package directory."
}
if ($TimestampServer -and !$SigningCertificateThumbprint) { throw "Timestamping requires a signing certificate." }

$archives = @{}
$inputs = Get-Content -LiteralPath (Join-Path $PSScriptRoot "portable-inputs.json") -Raw | ConvertFrom-Json
foreach ($inputArchive in $inputs) {
  $archives.Add($inputArchive.asset, $inputArchive.sha256)
}

$BuildId = [Guid]::NewGuid().ToString("N")
$PackageStage = Join-Path $OutputParent ".aus-package-$BuildId"
$Out = Join-Path $PackageStage $FolderName
$Work = Join-Path ($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Work)) ".aus-extract-$BuildId"
$Zip = if ($FinalZip) { Join-Path (Split-Path -Parent $FinalZip) ".aus-package-$BuildId.zip" } else { "" }

function Extract-ArchiveSafe($archive, $dest, [string[]]$members) {
  $asset = Split-Path -Leaf $archive
  if (!$archives.Contains($asset) -or (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $archives[$asset]) {
    throw "Archive failed SHA-256 verification: $asset"
  }
  New-Item -ItemType Directory -Force $dest | Out-Null
  if ($members) { tar.exe -xf $archive -C $dest @members } else { tar.exe -xf $archive -C $dest }
  if ($LASTEXITCODE -ne 0) { throw "extract failed: $archive" }
}

function Remove-StagingDirectory($path) {
  if (Test-Path -LiteralPath $path) {
    $resolved = (Resolve-Path -LiteralPath $path).Path
    if ($resolved -ne $path -or (Split-Path -Leaf $resolved) -notin @(".aus-package-$BuildId", ".aus-extract-$BuildId")) {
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
$models = Join-Path $data "models"
$rife = Join-Path $models "rife"
$runtime = Join-Path $data "runtime"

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

if ($Variant -eq "Full") {
  Extract-ArchiveSafe (Join-Path $Downloads "mpv-v0.42.0-x86_64-w64-mingw32-full.zip") (Join-Path $data "components/mpv") @("mpv.exe", "LICENSE.GPL")
  Extract-ArchiveSafe (Join-Path $Downloads "aji-0.35.1-windows-x64.zip") "$Work\aji"
  foreach ($n in "aji_encode.exe", "aji.dll", "aji_cuda.dll", "aji_dml.dll", "aji_trt.dll", "aji_vk.dll") {
    Copy-Item "$Work\aji\$n" $engine -Force
  }
  Extract-ArchiveSafe (Join-Path $Downloads "aji-0.35.1-trtrtx-backend-windows-x64.zip") "$Work\ajirtx"
  Get-ChildItem "$Work\ajirtx" -Recurse -Filter "aji_trtrtx.dll" | Select-Object -First 1 | Copy-Item -Destination $engine -Force

  Extract-ArchiveSafe (Join-Path $Downloads "dml-runtime-windows-x64.7z") $engine
  if (Test-Path "$engine\DirectML_LICENSE.txt") { Copy-Item "$engine\DirectML_LICENSE.txt" $lic -Force }

  Extract-ArchiveSafe (Join-Path $Downloads "ffmpeg-9.1-full_build-shared.7z") "$Work\ff"
  $ffbin = "$Work\ff\ffmpeg-9.1-full_build-shared\bin"
  Get-ChildItem $ffbin -Filter *.dll | Copy-Item -Destination $engine -Force
  Copy-Item "$ffbin\ffmpeg.exe", "$ffbin\ffprobe.exe" $engine -Force
  Copy-Item "$Work\ff\ffmpeg-9.1-full_build-shared\LICENSE" (Join-Path $lic "ffmpeg_LICENSE.txt") -Force

  Extract-ArchiveSafe (Join-Path $Downloads "videojanai-2.14.3-windows-x64.zip") "$Work\vj"
  Get-ChildItem "$Work\vj" -Recurse -Include *.onnx | Where-Object { $_.DirectoryName -like "*onnx" } | Copy-Item -Destination $models -Force
  Get-ChildItem "$Work\vj" -Recurse -Filter "vs_temporalfix_LICENSE.txt" | Select-Object -First 1 | Copy-Item -Destination $lic -Force
  Get-ChildItem "$Work\vj" -Recurse -Filter "THIRD_PARTY_NOTICES.txt" | Select-Object -First 1 | Copy-Item -Destination $lic -Force

  Extract-ArchiveSafe (Join-Path $Downloads "rife-fp16-2.7z") $rife @("rife_v4.26.onnx", "rife_v4.26_heavy.onnx", "rife_v4.22_lite.onnx")

  # UltraCompact, SuperUltraCompact and Real-ESRGAN are installed on demand.
  # Optional TensorRT runtime and builder packages are available from Components.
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

if ($Zip -ne "") {
  $zipDir = Split-Path $Zip -Parent
  if ($zipDir) { New-Item -ItemType Directory -Force $zipDir | Out-Null }
  # Use bsdtar (-a -cf) for fast streaming ZIP compression capable of multi-GB archives
  tar.exe -a -cf $Zip -C $PackageStage $FolderName
  if ($LASTEXITCODE -ne 0) { throw "ZIP creation failed: $Zip" }
}

$stats = Get-ChildItem -LiteralPath $Out -Recurse -File | Measure-Object Length -Sum
[IO.Directory]::Move($Out, $FinalOut)
Write-Host ("Assembled {0} at {1}: {2} files, {3:N1} MB" -f $Variant, $FinalOut, $stats.Count, ($stats.Sum / 1MB))
if ($FinalZip) {
  [IO.File]::Move($Zip, $FinalZip)
  $file = Get-Item -LiteralPath $FinalZip
  Write-Host ("ZIP {0}: {1:N1} MB ({2} bytes)" -f $file.FullName, ($file.Length / 1MB), $file.Length)
}
} finally {
  Remove-StagingDirectory $PackageStage
  Remove-StagingDirectory $Work
  if ($Zip -and (Test-Path -LiteralPath $Zip)) { Remove-Item -LiteralPath $Zip -Force }
}
