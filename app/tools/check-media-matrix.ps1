param([Parameter(Mandatory=$true)][string]$Studio,[switch]$Test8K)
$ErrorActionPreference='Stop'
$studioPath=(Resolve-Path -LiteralPath $Studio).Path
$exe=Join-Path $studioPath 'AnimeUpscaleStudio.exe'
$ff=Join-Path $studioPath 'data/components/engine/ffmpeg.exe'
$probe=Join-Path $studioPath 'data/components/engine/ffprobe.exe'
$work=Join-Path $PSScriptRoot ('../qa/matrix/'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work -Force | Out-Null
$work=(Resolve-Path $work).Path
$testFiles=Join-Path $work 'media'
New-Item -ItemType Directory -Path $testFiles | Out-Null
$inputs=Join-Path $PSScriptRoot '../qa/fixtures'
foreach ($name in 'sd-fields','hd-lines','variable','cadence') {Copy-Item "$inputs/$name.mkv" $testFiles}
& $ff -nostdin -v error -f lavfi -i 'testsrc2=size=192x108:rate=1:duration=1440' -f lavfi -i 'sine=frequency=250:duration=1440:sample_rate=16000' -c:v libx264 -preset ultrafast -g 10 -c:a aac -b:a 32k "$testFiles/long.mkv"
if ($LASTEXITCODE) {throw 'Failed to generate 24-minute timeline'}
& $ff -nostdin -v error -f lavfi -i 'testsrc2=size=3840x2160:rate=24:duration=0.5' -c:v libx265 -preset ultrafast -x265-params log-level=error -pix_fmt yuv420p10le -bsf:v 'hevc_metadata=colour_primaries=9:transfer_characteristics=16:matrix_coefficients=9' "$testFiles/hdr-tags.mkv"
if ($LASTEXITCODE) {throw 'Failed to generate HDR metadata test'}
$tags=(& $probe -v error -show_streams -of json "$testFiles/hdr-tags.mkv" | ConvertFrom-Json).streams[0]
if ($tags.color_transfer -ne 'smpte2084' -or $tags.color_primaries -ne 'bt2020' -or $tags.color_space -ne 'bt2020nc') {throw 'Invalid HDR fixture'}
$cfg=Join-Path $studioPath 'data/settings/settings.json'
if (!$studioPath.StartsWith((Resolve-Path "$PSScriptRoot/../qa/bench").Path+'\') -or !(Test-Path $cfg)) {throw 'Use the isolated candidate from compare-release.ps1'}
$original=[IO.File]::ReadAllBytes($cfg)
try {
  $settings=Get-Content $cfg -Raw | ConvertFrom-Json
  $settings | Add-Member -NotePropertyName deep_verify -NotePropertyValue $true -Force
  $settings.backend='auto'
  $settings.render.encode.encoder='hevc_nvenc'
  $settings.render.encode.preset='p5'
  [IO.File]::WriteAllText($cfg,($settings|ConvertTo-Json -Depth 10))
  $dest=Join-Path $work 'output'
  $batch=@('--cli','--output-dir',('"'+$dest+'"'))
  foreach($source in Get-ChildItem $testFiles -Filter '*.mkv') {
    if ($source.BaseName -ne 'hdr-tags') {$batch+=@('--input',('"'+$source.FullName+'"'))}
  }
  $proc=Start-Process -FilePath $exe -Wait -PassThru -WindowStyle Hidden -ArgumentList $batch -RedirectStandardOutput "$work/render.log" -RedirectStandardError "$work/render.err"
  if (!$Test8K) {
    $settings.render | Add-Member -NotePropertyName chain -NotePropertyValue @(@{resize_mode='percent';resize_pct=50}) -Force
    [IO.File]::WriteAllText($cfg,($settings|ConvertTo-Json -Depth 10))
  }
  $hdr=Start-Process -FilePath $exe -Wait -PassThru -WindowStyle Hidden -ArgumentList @('--cli','--input',('"'+$testFiles+'\hdr-tags.mkv"'),'--output-dir',('"'+$dest+'"')) -RedirectStandardOutput "$work/hdr.log" -RedirectStandardError "$work/hdr.err"
  Write-Host "Results in $work"
  function Get-VideoInspection([string]$Path) {
    $result=& $probe -v error -show_format -show_streams -of json $Path | ConvertFrom-Json
    if ($LASTEXITCODE) {throw $Path}
    return $result
  }
  $rows=foreach ($source in Get-ChildItem $testFiles -Filter '*.mkv') {
    $out=Get-ChildItem $dest -Filter ($source.BaseName+'*.mkv') | Select-Object -First 1
    if (!$out) {Write-Warning "Missing $($source.Name)";continue}
    $a=Get-VideoInspection $source.FullName
    $b=Get-VideoInspection $out.FullName
    $v=$b.streams[0]
    $delta=[math]::Abs([double]$a.format.duration-[double]$b.format.duration)
    if ($delta -gt 1.5 -or $a.streams.Count -ne $b.streams.Count) {throw $source.Name}
    if ($source.BaseName -eq 'hdr-tags' -and ($v.color_transfer -ne 'smpte2084' -or $v.color_primaries -ne 'bt2020')) {throw 'Lost HDR tags'}
    [pscustomobject]@{source=$source.Name;seconds=$b.format.duration;delta=$delta;width=$v.width;height=$v.height;format=$v.pix_fmt;transfer=$v.color_transfer}
  }
  $rows | Export-Csv "$work/results.csv"
  $rows | Format-Table
  if ($proc.ExitCode -or $hdr.ExitCode -or $rows.Count -ne 6) {Get-Content "$work/render.err","$work/hdr.err" -Tail 16;throw 'Matrix incomplete'}
  [IO.File]::WriteAllText("$work/bad.mkv",'invalid test stream')
  $fail=Start-Process -FilePath $exe -Wait -PassThru -WindowStyle Hidden -ArgumentList @('--cli','--input',('"'+$work+'\bad.mkv"'),'--output-dir',('"'+$dest+'"')) -RedirectStandardOutput "$work/invalid.log" -RedirectStandardError "$work/invalid.err"
  if (!$fail.ExitCode -or (Get-ChildItem $dest -Filter 'bad*')) {throw 'Damaged video accepted'}
  Write-Host 'Invalid stream rejected'
} finally {[IO.File]::WriteAllBytes($cfg,$original)}
