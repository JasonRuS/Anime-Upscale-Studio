param(
  [Parameter(Mandatory)][string]$Studio,
  [Parameter(Mandatory)][string]$Source,
  [Parameter(Mandatory)][string]$Result
)
# Check an untrimmed upscale with no frame-rate or track conversions.
$ErrorActionPreference = 'Stop'
$engine = Join-Path (Resolve-Path -LiteralPath $Studio).Path 'data/components/engine'
function Read-EpisodeInfo([string]$File) {
  $path = (Resolve-Path -LiteralPath $File).Path
  $json = & "$engine/ffprobe.exe" -v error -count_packets -show_entries stream=codec_type,codec_name,width,height,nb_read_packets:format=duration:chapter=start_time,end_time -of json $path
  if ($LASTEXITCODE) {throw "Cannot probe $path"}
  $json | ConvertFrom-Json
}
function Get-EpisodeDigest([string]$File,[string]$Track) {
  $path = (Resolve-Path -LiteralPath $File).Path
  $hash = & "$engine/ffmpeg.exe" -nostdin -v error -i $path -map $Track -c copy -f hash -hash SHA256 -
  if ($LASTEXITCODE -or $hash -notmatch '^SHA256=[a-fA-F0-9]{64}$') {throw "Cannot hash $Track in $path"}
  $hash
}
$a = Read-EpisodeInfo $Source
$b = Read-EpisodeInfo $Result
$inputVideo = $a.streams | Where-Object codec_type -eq video | Select-Object -First 1
$outputVideo = $b.streams | Where-Object codec_type -eq video | Select-Object -First 1
if (!$inputVideo.nb_read_packets -or $inputVideo.nb_read_packets -ne $outputVideo.nb_read_packets) {throw 'Video packet mismatch'}
if ([math]::Abs([double]$a.format.duration - [double]$b.format.duration) -gt .002) {throw 'Duration mismatch'}
if (($a.chapters | ConvertTo-Json -Compress) -ne ($b.chapters | ConvertTo-Json -Compress)) {throw 'Chapter mismatch'}
foreach ($kind in 'audio','subtitle') {
  $original = @($a.streams | Where-Object codec_type -eq $kind)
  $encoded = @($b.streams | Where-Object codec_type -eq $kind)
  if ($original.Count -ne $encoded.Count) {throw "Track count mismatch for $kind"}
  for ($i=0; $i -lt $original.Count; $i++) {
    $track = '0:{0}:{1}' -f $kind[0],$i
    if ($original[$i].codec_name -ne $encoded[$i].codec_name -or $original[$i].nb_read_packets -ne $encoded[$i].nb_read_packets) {throw "Stream mismatch for $track"}
    $digest = Get-EpisodeDigest $Source $track
    if ($digest -ne (Get-EpisodeDigest $Result $track)) {throw "Content mismatch for $track"}
    "$track $digest"
  }
}
"$($outputVideo.width)x$($outputVideo.height), $($outputVideo.nb_read_packets) packets, $($b.format.duration) s, $(@($b.chapters).Count) chapters"
