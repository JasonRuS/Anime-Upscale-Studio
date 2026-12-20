param([Parameter(Mandatory)][string]$Notes)
$ErrorActionPreference="Stop"
$repo="JasonRuS/Anime-Upscale-Studio"
$v=(Get-Content "$PSScriptRoot/../package.json" -Raw|ConvertFrom-Json).version
$dir=(Resolve-Path "$PSScriptRoot/../../release/v$v").Path
$exe=Join-Path $dir "AnimeUpscaleStudio-v$v.exe"
$files=@("$dir/AnimeUpscaleStudio-v$v-Full-Portable-win-x64.zip","$dir/AnimeUpscaleStudio-v$v-Light-Portable-win-x64.zip",$exe)
$source="$dir/Full/AnimeUpscaleStudio/AnimeUpscaleStudio.exe"
if((Get-FileHash $source).Hash -ne (Get-FileHash "$dir/Light/AnimeUpscaleStudio/AnimeUpscaleStudio.exe").Hash){throw "Different binaries"}
if((Get-Item $source).VersionInfo.ProductVersion -notin @($v,"$v.0")){throw "Incorrect binary version"}
if(!(Test-Path $exe)){Copy-Item $source $exe}
if((Get-FileHash $source).Hash -ne (Get-FileHash $exe).Hash){throw "Incorrect update EXE"}
$files|ForEach-Object {"$((Get-FileHash $_).Hash)  $(Split-Path -Leaf $_)"}|Set-Content "$dir/SHA256SUMS.txt" -Encoding ASCII
& "$PSScriptRoot/check-portable.ps1" -Release $dir
if(git status --porcelain){throw "Commit your changes first"}
$head=git rev-parse HEAD
if($LASTEXITCODE){throw "Missing commit"}
gh release create "v$v" @files "$dir/SHA256SUMS.txt" --repo $repo --target $head --title "Anime Upscale Studio $v" --draft --notes-file $Notes
if($LASTEXITCODE){throw "Release failed"}
