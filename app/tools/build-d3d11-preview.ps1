<#
  Build the optional D3D11 preview runtime against AnimeJaNai v0.35.1.
  Supply the extracted upstream tag, FFmpeg 9.1 shared build, and the
  NVIDIA cuda_cudart and cuda_crt 13.2.51 redistributable archives.
#>
param(
  [Parameter(Mandatory)][string]$LlvmBin,
  [Parameter(Mandatory)][string]$Upstream,
  [Parameter(Mandatory)][string]$Engine,
  [Parameter(Mandatory)][string]$Ffmpeg,
  [Parameter(Mandatory)][string]$CudaRuntime,
  [Parameter(Mandatory)][string]$CudaCrt,
  [Parameter(Mandatory)][string]$Out
)

$ErrorActionPreference = 'Stop'
$LlvmBin = (Resolve-Path -LiteralPath $LlvmBin).Path
$Upstream = (Resolve-Path -LiteralPath $Upstream).Path
$Engine = (Resolve-Path -LiteralPath $Engine).Path
$Ffmpeg = (Resolve-Path -LiteralPath $Ffmpeg).Path
$CudaRuntime = (Resolve-Path -LiteralPath $CudaRuntime).Path
$CudaCrt = (Resolve-Path -LiteralPath $CudaCrt).Path
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
if (Test-Path -LiteralPath $Out) { throw "Specify a new output directory: $Out" }
$native = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../native-preview')).Path
$buildParent = (Resolve-Path -LiteralPath (Split-Path -Parent $Out)).Path
$work = New-Item -ItemType Directory -Path (Join-Path $buildParent ('aus-preview-' + [guid]::NewGuid().ToString('N')))
$build = $work.FullName

function Assert-FileHash($Path, $Hash) {
  if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Hash.Trim()) {
    throw "D3D11 build input hash mismatch: $Path"
  }
}

function Add-SourceHook([string]$Text, [string]$Anchor, [string]$Replacement) {
  $index = $Text.IndexOf($Anchor, [StringComparison]::Ordinal)
  if ($index -lt 0 -or $index -ne $Text.LastIndexOf($Anchor, [StringComparison]::Ordinal)) {
    throw "Expected exactly one preview hook anchor: $Anchor"
  }
  return $Text.Remove($index, $Anchor.Length).Insert($index, $Replacement)
}

function Invoke-BuildTool($Tool, $Arguments) {
  & (Join-Path $LlvmBin $Tool) @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$Tool failed with exit code $LASTEXITCODE" }
}

try {
  $encode = Join-Path $Upstream 'src/encode.c'
  Assert-FileHash $encode '934CE6CCA0DD88FC5E6AF2935DFA437B2DE3E9540C6A5D5D50F5C9C740F855E4'
  Assert-FileHash (Join-Path $Upstream 'include/aji.h') '5C7443218963B34FAA7E06CF4882C76F566E755C8103EC76ECACB50FDF7335CA'
  $aji = Join-Path $Engine 'aji.dll'
  $engineHash = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../src-tauri/resources/texture-preview-aji.sha256')
  Assert-FileHash $aji $engineHash
  $runtime = Get-ChildItem -LiteralPath (Join-Path $CudaRuntime 'bin') -Recurse -File -Filter 'cudart64_13.dll'
  if (@($runtime).Count -ne 1) { throw 'Expected the Windows x64 CUDA runtime DLL.' }

  foreach ($dll in @($aji, $runtime.FullName, (Join-Path $env:WINDIR 'System32/nvcuda.dll'))) {
    $name = [IO.Path]::GetFileNameWithoutExtension($dll)
    $exports = Invoke-BuildTool 'llvm-readobj.exe' @('--coff-exports', $dll)
    @("LIBRARY $name.dll", 'EXPORTS') + ($exports | Select-String 'Name: (\S+)' |
      ForEach-Object { $_.Matches[0].Groups[1].Value }) |
      Set-Content -LiteralPath "$build/$name.def" -Encoding ascii
    Invoke-BuildTool 'x86_64-w64-mingw32-dlltool.exe' @('-d', "$build/$name.def", '-l', "$build/lib$name.dll.a")
  }

  $source = (Get-Content -Raw -LiteralPath $encode).Replace("`r`n", "`n")
  $source = Add-SourceHook $source '#include "aji.h"' "#include `"aji.h`"`n#include `"texture_export.h`""
  $source = Add-SourceHook $source '    int64_t          preview_at;' "    void *studio_texture_channel;`n    int64_t          preview_at;"
  $source = Add-SourceHook $source '    if (c->o.preview) {' "    studio_preview_export_frame(c->studio_texture_channel, to_encode, av_gettime_relative());`n    if (c->o.preview) {"
  $source = Add-SourceHook $source "static void cleanup(enc_ctx *c)`n{" "static void cleanup(enc_ctx *c)`n{`n    studio_preview_export_close(c->studio_texture_channel);"
  $source = Add-SourceHook $source '    enc_ctx c = {0};' "    enc_ctx c = {0};`n    c.studio_texture_channel = studio_preview_export_open(getenv(`"STUDIO_D3D11_PREVIEW`"));"
  [IO.File]::WriteAllText("$build/studio_encode.c", $source)
  Copy-Item -LiteralPath (Join-Path $Upstream 'src/utf8-argv.manifest') -Destination "$build/utf8-argv.manifest"
  Push-Location $build
  try {
    '1 24 "utf8-argv.manifest"' | Set-Content -LiteralPath 'utf8-argv.rc' -Encoding ascii
    Invoke-BuildTool 'x86_64-w64-mingw32-windres.exe' @('utf8-argv.rc', '-O', 'coff', '-o', 'utf8-argv.res')
  } finally { Pop-Location }

  $flags = @('-O2', '-DWINVER=0x0A00', '-D_WIN32_WINNT=0x0A00', '-DWIN32_LEAN_AND_MEAN')
  Invoke-BuildTool 'x86_64-w64-mingw32-clang.exe' ($flags + @(
    '-Wno-macro-redefined', "-I$native", "-I$Upstream/include", "-I$Ffmpeg/include",
    "-I$CudaRuntime/include", "-I$CudaCrt/include", '-c', "$build/studio_encode.c",
    '-o', "$build/studio_encode.o"))
  $libav = @('avformat', 'avcodec', 'avutil', 'avfilter', 'swscale' |
    ForEach-Object { "$Ffmpeg/lib/lib$_.dll.a" })
  Invoke-BuildTool 'x86_64-w64-mingw32-clang++.exe' ($flags + @(
    '-std=c++17', '-static', "-I$Ffmpeg/include", "-I$CudaRuntime/include",
    "$native/texture_export.cpp", "$build/studio_encode.o", "$build/utf8-argv.res",
    "$build/libaji.dll.a", "$build/libnvcuda.dll.a", "$build/libcudart64_13.dll.a"
  ) + $libav + @('-ldxguid', '-luuid', '-ldxgi', '-ld3d11', '-ld3dcompiler', '-o', "$build/aji_encode_d3d11.exe"))
  Invoke-BuildTool 'x86_64-w64-mingw32-clang++.exe' ($flags + @(
    '-std=c++17', '-static', "$native/texture_view.cpp", '-ld3d11', '-ldxgi',
    '-ldxguid', '-luuid', '-luser32', '-o', "$build/studio_d3d11_view.exe"))
  New-Item -ItemType Directory -Path $Out | Out-Null
  Copy-Item -LiteralPath "$build/aji_encode_d3d11.exe", "$build/studio_d3d11_view.exe", $runtime.FullName -Destination $Out
  Copy-Item -LiteralPath (Join-Path $CudaRuntime 'LICENSE') -Destination (Join-Path $Out 'CUDA-LICENSE.txt')
} finally {
  $actual = (Resolve-Path -LiteralPath $build).Path
  if ($actual -eq $build -and
      (Split-Path -Parent $actual) -eq $buildParent -and
      (Split-Path -Leaf $actual) -like 'aus-preview-*') {
    Remove-Item -LiteralPath $actual -Recurse -Force
  }
}
