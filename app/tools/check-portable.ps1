param([Parameter(Mandatory=$true)][string]$Release)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root=(Resolve-Path -LiteralPath $Release).Path
$version=(Get-Content "$PSScriptRoot/../package.json" -Raw | ConvertFrom-Json).version
foreach($variant in 'Light','Full'){
  $base=Join-Path $root "$variant/AnimeUpscaleStudio"
  $archive=Join-Path $root "AnimeUpscaleStudio-v$version-$variant-Portable-win-x64.zip"
  $fileHash=(Get-FileHash -LiteralPath $archive).Hash
  if (!(Select-String -Quiet -SimpleMatch "$fileHash  $([IO.Path]::GetFileName($archive))" "$root/SHA256SUMS.txt")) {throw "Archive hash mismatch: $variant"}
  $zip=[IO.Compression.ZipFile]::OpenRead($archive)
  try {
    $expected=@{}
    foreach($line in Get-Content -LiteralPath "$base/SHA256SUMS.txt"){
      if ($line -notmatch '^([a-fA-F0-9]{64})  (.+)$') {throw 'Bad manifest'}
      $expected[$Matches[2]]=$Matches[1]
    }
    $expected['SHA256SUMS.txt']=(Get-FileHash "$base/SHA256SUMS.txt").Hash
    $count=$expected.Count
    foreach($entry in $zip.Entries){
      if (!$entry.Name) {continue}
      if (!$entry.FullName.StartsWith('AnimeUpscaleStudio/')) {throw $entry.FullName}
      $rel=$entry.FullName.Substring('AnimeUpscaleStudio/'.Length)
      if ($rel -match '(UltraCompact\.onnx|4x_RealESRGAN_Anime_6B_fp32\.onnx|\.extra-(animejanai-compact|realesrgan-anime-6b)\.manifest\.json)$') {
        throw "Optional download bundled in $variant package: $rel"
      }
      if (!$expected.ContainsKey($rel) -or $rel -match '(^|/)\.\.(/|$)|^data/(queue|settings|webview|backup-before-v2|logs|temp)/') {throw "Unexpected entry: $rel"}
      $stream=$entry.Open()
      try {$hash=(Get-FileHash -InputStream $stream).Hash} finally {$stream.Dispose()}
      if ($hash -ne $expected[$rel] -or (Get-FileHash -LiteralPath "$base/$rel").Hash -ne $hash) {throw "Content differs: $rel"}
      $expected.Remove($rel)
    }
    if ($expected.Count) {throw "Missing entries: $($expected.Keys)"}
  } finally {$zip.Dispose()}
  if ((Test-Path "$base/data/components/engine/ffmpeg.exe") -ne ($variant -eq 'Full')) {throw 'Incorrect runtime'}
  $help=Start-Process -FilePath "$base/AnimeUpscaleStudio.exe" -WindowStyle Hidden -ArgumentList '--cli','--help' -Wait -PassThru
  if ($help.ExitCode) {throw "CLI failed: $variant"}
  Write-Host "$variant $version OK: $count manifest and ZIP entries, CLI returned 0."
}
