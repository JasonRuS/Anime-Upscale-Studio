// Small local PGS fixture on the real episode. Writes a two-second marker.
import {writeFileSync,mkdirSync} from "node:fs";
import {spawnSync} from "node:child_process";
import assert from "node:assert/strict";
import {resolve} from "node:path";
const dir=resolve("qa/pgs30");
mkdirSync(dir,{recursive:true});
const bin=resolve("qa/native30/Studio/data/components");
const file=resolve(dir,"test.sup");
const word=x=>[x>>8,x&255];
const dword=x=>[...word(x>>>16),...word(x)];
const parts=[];
function segment(t,type,payload){
 parts.push(Buffer.from([80,71,...dword(t*90000),...dword(0),type,...word(payload.length),...payload]));
}
const size=[...word(384),...word(216),0x20],pos=[...word(135),...word(178)];
segment(1,0x16,[...size,0,0,0x80,0,0,1,0,0,0,0,...pos]);
segment(1,0x17,[1,0,...pos,...word(114),...word(16)]);
segment(1,0x14,[0,0,0,16,128,128,0,1,235,128,128,255]);
const pixels=Array.from({length:16},()=>[0,0xc0,114,1,0,0]).flat();
segment(1,0x15,[0,0,0,0xc0,0,...word(4+pixels.length),...word(114),...word(16),...pixels]);
segment(1,0x80,[]);
segment(3,0x16,[...size,0,1,0,0,0,0]);
segment(3,0x80,[]);
writeFileSync(file,Buffer.concat(parts));
function run(path,args){
 const result=spawnSync(resolve(bin,path),args,{encoding:"utf8",windowsHide:true});
 assert.equal(result.status,0,result.stderr+result.stdout);
 return result.stdout+result.stderr;
}
const episode=resolve("qa/season21/S01E01.mkv"),sub=resolve(dir,"pgs.mkv");
run("engine/ffmpeg.exe",["-nostdin","-v","error","-y","-i",episode,"-i",file,"-map","0:v:0","-map","1:s:0","-t","5","-map_chapters","-1","-c","copy",sub]);
const info=run("engine/ffprobe.exe",["-v","error","-select_streams","s","-show_entries","stream=codec_name",sub]);
assert(info.includes("hdmv_pgs_subtitle"));
const hash=(s,sec)=>run("engine/ffmpeg.exe",["-v","error","-i",sub,...(s?["-filter_complex","[0:v][0:s]overlay[v]","-map","[v]"]:["-map","0:v","-vf","format=yuv420p"]),"-ss",sec,"-frames:v","1","-pix_fmt","yuv420p","-f","hash","-hash","sha256","-"]);
assert.notEqual(hash(true,"1"),hash(false,"1"));
assert.equal(hash(true,"3"),hash(false,"3"));
const playback=run("mpv/mpv.com",["--no-config","--vo=null","--ao=null","--frames=95","--untimed","--sid=1","--",sub]);
assert(/--sid=1.*pgs/i.test(playback),playback.slice(0,400));
console.log("PGS overlay and mpv selection OK");
