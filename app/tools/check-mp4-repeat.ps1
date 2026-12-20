param(
  [Parameter(Mandatory)][string]$Studio,
  [Parameter(Mandatory)][string]$Video,
  [ValidateRange(1,100)][int]$Repeats = 5
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Studio).Path
if (!$root.StartsWith((Resolve-Path "$PSScriptRoot/../qa/bench").Path + '\')) {throw 'Use an isolated QA build'}
$inputFile = (Resolve-Path -LiteralPath $Video).Path
$settings = Get-Content -LiteralPath "$root/data/settings/settings.json" -Raw | ConvertFrom-Json
if ($settings.render.container -ne 'mp4' -or !$settings.render.skip_existing_outputs) {throw 'Expected MP4 and skip existing outputs'}
$work = (New-Item -ItemType Directory "$PSScriptRoot/../qa/mp4-$([guid]::NewGuid().ToString('N'))").FullName
Write-Output $work
$exe = "$root/AnimeUpscaleStudio.exe"
foreach ($pass in 0..$Repeats) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath $exe -Wait -PassThru -WindowStyle Hidden -ArgumentList @(
        '--cli','--input',('"'+$inputFile+'"'),'--output-dir',('"'+$work+'"')
    ) -RedirectStandardOutput "$work/$pass.log" -RedirectStandardError "$work/$pass.err"
    if ($proc.ExitCode) {throw "Render failed: $work/$pass.err"}
    $files = @(Get-ChildItem -LiteralPath $work -File -Filter '*.mp4')
    if ($files.Count -ne 1) {throw "Unexpected output count: $($files.Count)"}
    $file = $files[0]
    if ($pass -eq 0) {
        $stamp = $file.LastWriteTimeUtc
        $hash = (Get-FileHash -LiteralPath $file.FullName).Hash
    } elseif ($stamp -ne $file.LastWriteTimeUtc -or !(Select-String -Quiet -SimpleMatch 'Skipped (verified existing output)' "$work/$pass.log")) {
        throw "Expected a verified skip on pass $pass"
    }
    "Pass $pass elapsed $($timer.Elapsed.TotalSeconds) s"
}
if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $hash) {throw 'File changed'}
& "$root/data/components/engine/ffmpeg.exe" -nostdin -v error -xerror -i $file.FullName -map 0:v:0 -map 0:a? -f null -
if ($LASTEXITCODE) {throw 'Decode failed'}
function Read-Mp4AudioTags([string]$Path) {
    $json = & "$root/data/components/engine/ffprobe.exe" -v error -select_streams a -show_entries stream_tags=language,handler_name,name -of json $Path
    if ($LASTEXITCODE) {throw "Cannot inspect tracks: $Path"}
    foreach ($stream in ($json | ConvertFrom-Json).streams) {
        [pscustomobject]@{language=$stream.tags.language;handler=$stream.tags.handler_name;name=$stream.tags.name}
    }
}
$original = @(Read-Mp4AudioTags $inputFile)
$encoded = @(Read-Mp4AudioTags $file.FullName)
if (($original | ConvertTo-Json -Compress) -ne ($encoded | ConvertTo-Json -Compress)) {throw 'Audio tags changed'}
"Verified audio tags on $($encoded.Count) tracks"
& "$PSScriptRoot/check-episode.ps1" -Studio $root -Source $inputFile -Result $file.FullName
