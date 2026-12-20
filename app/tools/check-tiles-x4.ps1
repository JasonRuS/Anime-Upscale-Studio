param([Parameter(Mandatory=$true)][string]$Studio)
$ErrorActionPreference='Stop'
$data=(Resolve-Path "$Studio/data").Path
$engine="$data/components/engine"
$ff="$engine/ffmpeg.exe"
$work=(New-Item -ItemType Directory -Path "$PSScriptRoot/../qa/tiles-$([guid]::NewGuid().ToString('N'))").FullName
@'
[global]
config_version=2
backend=CUDA
native=yes
reuse_held_frames=yes
logging=yes
[slot_1]
profile_name=Anime Upscale Studio
chain_1_min_resolution=0x0
chain_1_max_resolution=0x0
chain_1_min_fps=0
chain_1_max_fps=0
chain_1_model_1_name=custom/4x_RealESRGAN_Anime_6B_fp32
chain_1_model_1_resize_height_before_upscale=0
chain_1_model_1_resize_factor_before_upscale=100
chain_1_upscale=yes
chain_1_rife=no
'@ | Set-Content "$work/model.conf" -Encoding ascii
& $ff -v error -ss 300 -i "$PSScriptRoot/../qa/season21/S01E01.mkv" -frames:v 12 -map 0:v:0 -vf scale=768:432 -c:v ffv1 "$work/source.mkv"
if($LASTEXITCODE){throw 'Source failed'}
$inputs=@()
$graph=''
for($i=0;$i -lt 4;$i++){
  $x=$i%2
  $y=[int]($i -ge 2)
  $crop="crop=432:$((432,96)[$y]):$(336*$x):$(336*$y)"
  & $ff -nostdin -v error -y -xerror -i "$work/source.mkv" -map 0:v:0 -vf $crop -c:v ffv1 -fps_mode passthrough "$work/crop.mkv"
  if($LASTEXITCODE){throw "Crop $i failed"}
  $out="$work/part-$i.mkv"
  & "$engine/aji_encode.exe" --input "$work/crop.mkv" --output $out --conf "$work/model.conf" --slot 1 --model-dir "$data/models" --vcodec ffv1 --vquality "-level 3 -slicecrc 1" --pix-fmt yuv420p10 --backend cuda --decoder cpu --deinterlace off --square-pixels off --progress line --overwrite --no-audio --no-subs --no-chapters --no-reuse-held-frames
  if($LASTEXITCODE){throw "Tile $i failed"}
  $inputs+=@('-threads','1','-i',$out)
  $graph+="[${i}:v]crop=1536:$((1536,192)[$y]):$(192*$x):$(192*$y)[t$i];"
}
$graph+='[t0][t1][t2][t3]xstack=inputs=4:layout=0_0|1536_0|0_1536|1536_1536:shortest=1[out]'
& $ff -v error -xerror @inputs -filter_complex $graph -map '[out]' -c:v ffv1 -fps_mode passthrough "$work/join.mkv"
if($LASTEXITCODE){throw 'Join failed'}
$v=(& "$engine/ffprobe.exe" -v error -count_frames -show_streams -of json "$work/join.mkv" | ConvertFrom-Json).streams[0]
if($v.nb_read_frames -ne 12 -or $v.width -ne 3072 -or $v.height -ne 1728 -or $v.pix_fmt -ne 'yuv420p10le'){throw 'Invalid output'}
"Verified 12 frames at 3072x1728 in $work"
