# Append-only portable installs. Keep this script beside the previous executable.
[CmdletBinding(DefaultParameterSetName='Install')]
param(
  [Parameter(Mandatory,ParameterSetName='Install')][string]$Archive,
  [Parameter(Mandatory,ParameterSetName='Install')][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$Sha256,
  [Parameter(Mandatory,ParameterSetName='Rollback')][switch]$Rollback,
  [switch]$Launch
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $PSScriptRoot).Path
$previous=Join-Path $root 'AnimeUpscaleStudio.exe'
if(!(Test-Path -LiteralPath $previous -PathType Leaf)){throw 'Keep Update-Studio.ps1 beside AnimeUpscaleStudio.exe'}
if($Rollback){
  # Do not execute files or follow paths from a downloaded package.
  if($Launch){Start-Process -FilePath $previous -WindowStyle Normal}
  Write-Output $previous
  return
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$source=(Resolve-Path -LiteralPath $Archive).Path
if((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $Sha256){throw 'ZIP SHA-256 mismatch'}
$zip=[IO.Compression.ZipFile]::OpenRead($source)
try{
  $target=Join-Path (Split-Path -Parent $root) ("Studio-"+$Sha256.Substring(0,12))
  if(Test-Path -LiteralPath $target){throw 'This version already has a folder'}
  $prefix='AnimeUpscaleStudio/'
  $manifest=$zip.GetEntry($prefix+'SHA256SUMS.txt')
  if(!$manifest -or $manifest.Length -gt 1000000){throw 'Missing manifest'}
  $reader=[IO.StreamReader]::new($manifest.Open())
  $files=@{}
  try{
    while($null -ne ($line=$reader.ReadLine())){
      if($line -notmatch '^([a-fA-F0-9]{64})  (.+)$'){throw 'Invalid manifest'}
      $files.Add($Matches[2],$Matches[1])
    }
  }finally{$reader.Dispose()}
  if(!$files.ContainsKey('AnimeUpscaleStudio.exe')){throw 'Missing application'}
  $size=0
  foreach($entry in $zip.Entries){
    if(!$entry.Name){continue}
    $name=$entry.FullName
    if(!$name.StartsWith($prefix) -or $name -match '[\\:]|(^|/)\.{1,2}(/|$)|[. ](/|$)'){throw 'Invalid archive path'}
    $rel=$name.Substring($prefix.Length)
    if($rel -match '^data/(queue|settings|webview|backup-before-v2|logs|temp)/'){throw 'Unexpected user data'}
    $size+=$entry.Length
    if($size -gt 8GB){throw 'Package too large'}
    if($entry -eq $manifest){continue}
    if(!$files.ContainsKey($rel)){throw 'Unlisted file'}
    $stream=$entry.Open()
    try{if((Get-FileHash -InputStream $stream).Hash -ne $files[$rel]){throw "Invalid file hash $rel"}}finally{$stream.Dispose()}
    $files.Remove($rel)
  }
  if($files.Count){throw 'Package incomplete'}
  New-Item -ItemType Directory -Path $target -ErrorAction Stop | Out-Null
  [IO.Compression.ZipFileExtensions]::ExtractToDirectory($zip,$target)
  if($Launch){Start-Process -FilePath (Join-Path $target 'AnimeUpscaleStudio/AnimeUpscaleStudio.exe') -WindowStyle Normal}
  Write-Output (Join-Path $target 'AnimeUpscaleStudio/AnimeUpscaleStudio.exe')
  Write-Output "Previous version retained at $previous"
}finally{$zip.Dispose()}
