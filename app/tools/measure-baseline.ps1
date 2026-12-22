param([string]$Runtime = "$PSScriptRoot/../../release/v$((Get-Content -Raw -LiteralPath "$PSScriptRoot/../src-tauri/tauri.conf.json" | ConvertFrom-Json).version)/Full/AnimeUpscaleStudio",
      [string]$Output = "$PSScriptRoot/../qa/fixtures")
$ErrorActionPreference = 'Stop'
$engine = Join-Path $Runtime 'data/components/engine'
$ff = Join-Path $engine 'ffmpeg.exe'
$probe = Join-Path $engine 'ffprobe.exe'
New-Item -ItemType Directory -Force -Path $Output | Out-Null
$results = foreach ($case in @(
    @('sd-fields','720x480','60000/1001','tinterlace=interleave_top'),
    @('hd-lines','1280x720','24000/1001','format=yuv420p10le'),
    @('cadence','720x480','24000/1001','telecine=pattern=23'),
    @('variable','640x360','30','select=not(mod(n\,2))+not(mod(n\,3))'),
    @('gradients','1920x1080','24','hue=s=0,format=yuv420p10le')
)) {
    $file = Join-Path $Output ($case[0]+'.mkv')
    if (!(Test-Path -LiteralPath $file)) {
        & $ff -nostdin -v error -n -f lavfi -i "testsrc2=size=$($case[1]):rate=$($case[2]):duration=5" -f lavfi -i 'sine=duration=5' -vf $case[3] -fps_mode vfr -c:v libx264 -preset ultrafast -crf 18 -c:a flac $file
        if ($LASTEXITCODE) { throw $file }
    }
    $info = & $probe -v error -show_streams -show_format -of json $file | ConvertFrom-Json
    if ($LASTEXITCODE -or $info.streams.Count -ne 2) { throw $file }
    $runs = foreach ($i in 1..4) {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        & $ff -nostdin -v error -xerror -i $file -map 0:v:0 -f null -
        if ($LASTEXITCODE) { throw $file }
        $timer.ElapsedMilliseconds
    }
    [pscustomobject]@{name=$case[0]; hash=(Get-FileHash $file).Hash; bytes=$info.format.size; first_decode_ms=$runs[0]; warm_decode_ms=$runs[1..3]; streams=$info.streams}
}
[pscustomobject]@{date=(Get-Date -Format o); ffmpeg=(& $ff -version)[0]; cpu=$env:PROCESSOR_IDENTIFIER; samples=$results} | ConvertTo-Json -Depth 10 | Set-Content -Encoding utf8 (Join-Path $Output 'baseline.json')
$results | Format-Table name,bytes,first_decode_ms,warm_decode_ms
