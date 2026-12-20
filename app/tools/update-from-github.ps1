#Requires -Version 7.2
# Download a release to an existing portable Studio folder, including from private GitHub.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Studio,[switch]$CheckOnly)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $Studio).Path
$repo='JasonRuS/Anime-Upscale-Studio'
# Ignore retired EXEs left in the folder for rollback.
$versions=@(Get-ChildItem -LiteralPath $root -File | Where-Object Name -Match '^AnimeUpscaleStudio(-v\d+\.\d+\.\d+)?\.exe$' |
    ForEach-Object { [version]$_.VersionInfo.ProductVersion })
if(!$versions.Count){throw 'Choose the folder containing AnimeUpscaleStudio.exe'}
$current=$versions | Where-Object { $_.ToString(3) -notin '4.2.0','4.3.0','4.4.0' } |
    Sort-Object -Descending | Select-Object -First 1
if(!$current){$current=[version]'0.0.0'}
$raw=gh api "repos/$repo/releases/latest" --hostname github.com
if($LASTEXITCODE){throw 'Sign in with gh auth login and check repository access'}
$release=$raw|ConvertFrom-Json
if($release.draft -or $release.prerelease -or $release.tag_name -cnotmatch '^v(\d+\.\d+\.\d+)$'){throw 'Invalid release'}
$v=$Matches[1]
if($v -in '4.2.0','4.3.0','4.4.0'){throw 'Legacy release cached by GitHub. Try again later.'}
"Installed $current / Latest $v"
if($CheckOnly -or [version]$v -le $current){return}
$name="AnimeUpscaleStudio-v$v.exe"
$asset=@($release.assets|Where-Object name -CEQ $name)
if($asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:([a-f0-9]{64})$'){throw 'Release lacks SHA-256'}
$expected=$Matches[1]
$target=Join-Path $root $name
if(Test-Path -LiteralPath $target){throw 'Destination already exists'}
$tmp=Join-Path $root "$([guid]::NewGuid()).part"
try{
  gh release download $release.tag_name --repo "github.com/$repo" --pattern $name --output $tmp
  if($LASTEXITCODE -or (Get-Item -LiteralPath $tmp).Length -ne $asset[0].size -or (Get-FileHash -LiteralPath $tmp).Hash -ne $expected){throw 'Release download failed verification'}
  [IO.File]::Move($tmp,$target)
  "Verified $target. Close Studio before starting this version."
}finally{
  if(Test-Path -LiteralPath $tmp){Remove-Item -LiteralPath $tmp}
}
