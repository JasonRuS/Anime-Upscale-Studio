param(
  [Parameter(Mandatory = $true)]
  [string]$ComponentsDir
)

$ErrorActionPreference = 'Stop'
$runtime = (Resolve-Path -LiteralPath $ComponentsDir).Path
$ffmpeg = Join-Path $runtime 'data/components/engine/ffmpeg.exe'
if (-not (Test-Path -LiteralPath $ffmpeg -PathType Leaf)) { throw "FFmpeg missing: $ffmpeg" }
$fixture = Join-Path ([IO.Path]::GetTempPath()) "aus-passthrough-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Path $fixture | Out-Null
$font = Join-Path $env:WINDIR 'Fonts/arial.ttf'
if (-not (Test-Path -LiteralPath $font -PathType Leaf)) { throw "Fixture font missing: $font" }

@'
[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 240

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.30,0:00:01.40,Default,,0,0,0,,Fixture
'@ | Set-Content -LiteralPath (Join-Path $fixture 'fixture.ass') -Encoding ascii
@'
1
00:00:00,500 --> 00:00:01,600
Subtitle test
'@ | Set-Content -LiteralPath (Join-Path $fixture 'fixture.srt') -Encoding ascii
@'
;FFMETADATA1
title=Pass-through fixture
[CHAPTER]
TIMEBASE=1/1000
START=0
END=900
title=First
[CHAPTER]
TIMEBASE=1/1000
START=900
END=2000
title=Second
'@ | Set-Content -LiteralPath (Join-Path $fixture 'chapters.ffmeta') -Encoding ascii

function New-Fixture([string[]]$Arguments) {
  & $ffmpeg -v error @Arguments
  if ($LASTEXITCODE -ne 0) { throw 'Fixture generation failed' }
}

$video = 'testsrc2=size=320x240:rate=24:duration=2'
Push-Location -LiteralPath $fixture
try {
  New-Fixture @(
    '-f','lavfi','-i',$video,'-f','lavfi','-i','sine=frequency=440:duration=2',
    '-itsoffset','0.125','-f','lavfi','-i','sine=frequency=880:duration=1.7',
    '-i','fixture.ass','-i','fixture.srt','-f','ffmetadata','-i','chapters.ffmeta',
    '-map','0:v','-map','1:a','-map','3:s','-map','2:a','-map','4:s',
    '-map_metadata','5','-map_chapters','5','-c:v','libx264','-preset','ultrafast',
    '-c:a:0','flac','-c:a:1','aac','-c:s','copy',
    '-metadata:s:a:0','language=jpn','-metadata:s:a:0','title=Original',
    '-metadata:s:a:1','language=eng','-metadata:s:a:1','title=Dub',
    '-metadata:s:s:0','language=eng','-metadata:s:s:0','title=Signs',
    '-metadata:s:s:1','language=rus','-metadata:s:s:1','title=Translation',
    '-disposition:a:0','default','-disposition:a:1','comment',
    '-disposition:s:0','forced','-disposition:s:1','default',
    '-attach',$font,'-metadata:s:t:0','mimetype=application/x-truetype-font','original.mkv'
  )
  New-Fixture @(
    '-f','lavfi','-i',$video,'-f','lavfi','-i','sine=frequency=420:duration=2',
    '-vf','subtitles=fixture.ass','-c:v','libx264','-preset','ultrafast',
    '-c:a','aac','-metadata:s:a','language=eng',
    '-metadata','creation_time=2026-11-19T12:22:23Z','baked.mp4'
  )
  New-Fixture @(
    '-f','lavfi','-i',$video,'-f','lavfi','-i','sine=frequency=420:duration=2',
    '-c:v','libx264','-preset','ultrafast','-c:a','aac',
    '-metadata:s:a:0','name=Named AAC','-metadata:s:a:0','language=eng',
    '-disposition:a:0','default','named.mkv'
  )
  New-Fixture @(
    '-i','named.mkv','-itsoffset','0.125','-f','lavfi','-i','sine=frequency=880:duration=1.6',
    '-i','fixture.ass','-map','0:v','-map','0:a','-map','1:a','-map','2:s',
    '-c','copy','-c:a:1','wavpack','-metadata:s:a:1','title=Commentary',
    '-metadata:s:a:1','language=jpn','-disposition:a:1','0',
    '-metadata:s:s:0','language=eng','-disposition:s:0','default','convert.mkv'
  )
  New-Fixture @(
    '-f','lavfi','-i',$video,'-f','lavfi','-i','sine=frequency=420:duration=2',
    '-i','fixture.srt','-f','ffmetadata','-i','chapters.ffmeta',
    '-map','0:v','-map','1:a','-map','2:s','-map_metadata','3','-map_chapters','3',
    '-c:v','libx264','-preset','ultrafast','-c:a','aac','-c:s','mov_text',
    '-metadata:s:s:0','language=eng','-disposition:s:0','default',
    '-metadata','creation_time=2026-11-19T12:22:23Z','timed.mp4'
  )
  New-Fixture @(
    '-copyts','-itsoffset','0.250','-f','lavfi','-i',$video,
    '-f','lavfi','-i','sine=frequency=420:duration=2.25',
    '-map','0:v','-map','1:a','-c:v','libx264','-preset','ultrafast','-c:a','flac',
    '-avoid_negative_ts','disabled','shifted.mkv'
  )
  New-Fixture @(
    '-f','lavfi','-i',$video,'-f','lavfi','-i','sine=frequency=420:duration=2',
    '-vf','select=not(mod(n\,2))+not(mod(n\,3))','-fps_mode','vfr',
    '-c:v','libx264','-preset','ultrafast','-c:a','aac','vfr.mp4'
  )
  New-Fixture @('-f','lavfi','-i',$video,'-c:v','libx264','-preset','ultrafast','silent.mp4')
} finally {
  Pop-Location
}

$env:STUDIO_PASSTHROUGH_FIXTURES = $fixture
$env:STUDIO_PASSTHROUGH_COMPONENTS = $runtime
Write-Host "Fixtures: $fixture"
$manifest = Join-Path (Split-Path -Parent $PSScriptRoot) 'src-tauri/Cargo.toml'
cargo test --locked --manifest-path $manifest passthrough_render_smoke -- --ignored --nocapture
exit $LASTEXITCODE
