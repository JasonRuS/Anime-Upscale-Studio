param(
 [Parameter(Mandatory)][string]$Studio,
 [Parameter(Mandatory)][string]$Video,
 [ValidateRange(1,100)][int]$Passes=3
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $Studio).Path
if(!$root.StartsWith((Resolve-Path "$PSScriptRoot/../qa/bench").Path+'\')){throw 'Use an isolated QA build'}
$inputFile=(Resolve-Path -LiteralPath $Video).Path
$work=(New-Item -ItemType Directory -Path "$PSScriptRoot/../qa/stress-$([guid]::NewGuid().ToString('N'))").FullName
function Read-VideoPackets([string]$Path) {
  $info=& "$root/data/components/engine/ffprobe.exe" -v error -select_streams v:0 -count_packets -show_entries stream=nb_read_packets,width,height:format=duration -of json $Path | ConvertFrom-Json
  if($LASTEXITCODE -or !$info.streams[0].nb_read_packets){throw 'Missing video stream'}
  return $info
}
$source=Read-VideoPackets $inputFile
foreach($n in 1..$Passes){
  $folder=(New-Item -ItemType Directory "$work/pass-$n").FullName
  $timer=[Diagnostics.Stopwatch]::StartNew()
  $p=Start-Process -FilePath "$root/AnimeUpscaleStudio.exe" -Wait -PassThru -WindowStyle Hidden -ArgumentList @('--cli','--input',('"'+$inputFile+'"'),'--output-dir',('"'+$folder+'"')) -RedirectStandardOutput "$folder/stdout.log" -RedirectStandardError "$folder/stderr.log"
  if($p.ExitCode){throw "Pass $n failed. See $folder"}
  $output=Get-ChildItem -LiteralPath $folder -File | Where-Object Extension -In '.mkv','.mp4','.mov' | Select-Object -First 1
  $result=Read-VideoPackets $output.FullName
  if($result.streams[0].nb_read_packets -ne $source.streams[0].nb_read_packets -or [Math]::Abs([double]$source.format.duration-[double]$result.format.duration) -gt .15){throw 'Timeline differs. Use CFR without interpolation or trims.'}
  [pscustomobject]@{Pass=$n;Seconds=$timer.Elapsed.TotalSeconds;Packets=$result.streams[0].nb_read_packets;Bytes=$output.Length} | Export-Csv "$work/results.csv" -Append
}
Get-Content "$work/results.csv"
