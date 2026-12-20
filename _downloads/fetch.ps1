param([switch]$IncludeTensorRt)

$ErrorActionPreference = 'Stop'
$inputs = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\app\tools\portable-inputs.json') -Raw | ConvertFrom-Json
if ($IncludeTensorRt) {
  $index = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\app\src-tauri\resources\packs-windows-x64.json') -Raw | ConvertFrom-Json
  $names = @('trt-runtime', 'trtrtx-runtime', 'trt-sm75', 'trt-sm86', 'trt-sm89', 'trt-sm120')
  $inputs += @($index.packs | Where-Object name -In $names)
}

foreach ($item in $inputs) {
  $destination = Join-Path $PSScriptRoot $item.asset
  if (Test-Path -LiteralPath $destination) {
    if ((Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash -ne $item.sha256) {
      throw "Cached archive failed SHA-256 verification: $destination"
    }
    Write-Output "Verified $($item.asset)"
    continue
  }

  $temporary = "$destination.$([Guid]::NewGuid().ToString('N')).part"
  try {
    curl.exe --fail --location --silent --show-error --output $temporary $item.url
    if ($LASTEXITCODE -ne 0) { throw "Download failed: $($item.asset)" }
    if ((Get-FileHash -LiteralPath $temporary -Algorithm SHA256).Hash -ne $item.sha256) {
      throw "Downloaded archive failed SHA-256 verification: $($item.asset)"
    }
    [IO.File]::Move($temporary, $destination)
    Write-Output "Downloaded and verified $($item.asset)"
  } finally {
    if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary -Force }
  }
}
