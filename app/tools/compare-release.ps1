param([Parameter(Mandatory=$true)][string]$Candidate,
 [string]$Reference="$PSScriptRoot/../../release/v1.5.0/Full/AnimeUpscaleStudio",
 [string]$Target="$PSScriptRoot/../qa/bench")
$ErrorActionPreference='Stop'
$root=Join-Path $Target ([Guid]::NewGuid().ToString("N"))
$engine=Join-Path $Reference 'data/components/engine'
New-Item -ItemType Directory -Path $root -Force | Out-Null
$root=(Resolve-Path $root).Path
$clip=Join-Path $root 'input.mkv'
& "$engine/ffmpeg.exe" -nostdin -v error -f lavfi -i testsrc2=size=480x270:rate=24:duration=12 -f lavfi -i sine=duration=12 -c:v libx264 -preset fast -crf 18 -c:a aac $clip
if ($LASTEXITCODE) {throw 'fixture error'}
$variants=@{reference=$Reference;candidate=$Candidate}
foreach ($key in $variants.Keys) {
  $dir=Join-Path $root $key
  New-Item -ItemType Directory -Path "$dir/data/settings" -Force | Out-Null
  $package=$variants[$key]
  if (Test-Path -LiteralPath $package -PathType Leaf) { Copy-Item $package $dir; $package=$Reference } else { Copy-Item "$package/AnimeUpscaleStudio.exe" $dir }
  foreach ($sub in 'components','models','runtime') {Copy-Item "$package/data/$sub" "$dir/data/" -Recurse}
  $config='{"backend":"vulkan","language":"en","render":{"encode":{"encoder":"libx264","preset":"veryfast","quality":18}}}'
  [IO.File]::WriteAllText("$dir/data/settings/settings.json",$config)
}
$rows = foreach ($iteration in 0..3) {
  foreach ($key in ('reference','candidate')) {
    $dir=Join-Path $root $key
    $dest="$dir/run-$iteration"
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $process=Start-Process -FilePath "$dir/AnimeUpscaleStudio.exe" -WindowStyle Hidden -Wait -PassThru -ArgumentList @('--cli','--input',('"' + $clip + '"'),'--output-dir',('"' + $dest + '"')) -RedirectStandardOutput "$dest.log" -RedirectStandardError "$dest.err"
    $timer.Stop()
    if ($process.ExitCode) { Get-Content "$dest.err" -Tail 10 | Write-Host; throw "Render failed in $dest" }
    $output=Get-ChildItem $dest -Filter *.mkv | Select-Object -First 1
    if (!$output) {throw 'No result'}
    $video = & "$engine/ffprobe.exe" -v error -select_streams v:0 -show_entries stream=codec_name,width,height,avg_frame_rate -of json $output.FullName | ConvertFrom-Json
    if ($LASTEXITCODE -or !$video.streams) {throw 'probe failed'}
    $hash=& "$engine/ffmpeg.exe" -v error -xerror -i $output.FullName -map 0:v:0 -f hash -hash sha256 -
    if ($LASTEXITCODE) {throw 'decode failed'}
    [pscustomobject]@{variant=$key;run=$iteration;ms=$timer.ElapsedMilliseconds;codec=$video.streams[0].codec_name; width=$video.streams[0].width;height=$video.streams[0].height;decoded=$hash}
  }
}
$rows | Export-Csv "$root/measurements.csv" -NoTypeInformation
$rows | Format-Table variant,run,ms,codec,width,height
Write-Host $root
if (($rows.decoded|Sort-Object -Unique).Count -gt 1) {throw 'Decoded video differs'}
$old=($rows|Where-Object {$_.variant -eq 'reference' -and $_.run -gt 0}|Sort-Object ms)[1].ms
$new=($rows|Where-Object {$_.variant -eq 'candidate' -and $_.run -gt 0}|Sort-Object ms)[1].ms
Write-Host "Median duration: $old vs $new ms. Change $([math]::Round(100*($new/$old-1),2))%."
