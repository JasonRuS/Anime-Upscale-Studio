param([Parameter(Mandatory)][string]$Notes, [string]$Release, [switch]$CheckOnly)
$ErrorActionPreference="Stop"
$repo="JasonRuS/Anime-Upscale-Studio"
$v=(Get-Content "$PSScriptRoot/../package.json" -Raw|ConvertFrom-Json).version
if(!$Release){$Release="$PSScriptRoot/../../release/v$v"}
$dir=(Resolve-Path -LiteralPath $Release).Path
$files=@("$dir/AnimeUpscaleStudio-v$v.zip","$dir/AnimeUpscaleStudio-v$v.exe")
& "$PSScriptRoot/check-portable.ps1" -Release $dir
if($CheckOnly){return}
if(git status --porcelain){throw "Commit your changes first"}
$head=git rev-parse HEAD
if($LASTEXITCODE){throw "Missing commit"}
gh release create "v$v" @files "$dir/SHA256SUMS.txt" --repo $repo --target $head --title "Anime Upscale Studio $v" --draft --notes-file $Notes
if($LASTEXITCODE){throw "Release failed"}
