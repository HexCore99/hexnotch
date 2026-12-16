import subprocess as sp,json,sys,os
from pathlib import Path
os.chdir(Path(__file__).resolve().parents[1])
def ff(*args):sp.run(['ffmpeg','-v','error','-y',*map(str,args)],check=True)
def meta(path):
 p=json.loads(sp.check_output(['ffprobe','-v','error','-show_streams','-show_format','-of','json',str(path)]))
 assert len(p['streams'])==1
 s=p['streams'][0];f=p['format']
 return dict(path=str(path).replace('\\','/'),width=s['width'],height=s['height'],fps=s['r_frame_rate'],average=s['avg_frame_rate'],codec=s['codec_name'],duration=float(f['duration']),bytes=int(f['size']))
from cuts import group,trim
def process(name,raw=None):
 intro=name=='intro'
 category=group(name)
 mp=Path('intro/intro.mp4' if intro else 'features/'+category+'/'+name+'.mp4')
 web=Path('intro/intro.webm' if intro else 'features/'+category+'/'+name+'.webm')
 poster=Path('intro/poster.webp' if intro else 'posters/'+name+'.webp')
 for p in [mp,web,poster,Path('qa/x')]:p.parent.mkdir(exist_ok=True,parents=True)
 src=raw or (Path('raw/customize.mkv') if name=='mark-switch' else None) or Path('raw/'+name+'.mkv')
 inp=['-i',src,*trim(name),'-an','-pix_fmt','yuv420p','-fps_mode','vfr']
 if not mp.exists():ff(*inp,'-c:v','libx264','-threads',5,'-preset','fast','-crf',16,'-movflags','+faststart',mp)
 if not web.exists():ff(*inp,'-c:v','libvpx-vp9','-row-mt',1,'-threads',6,'-tile-columns',2,'-speed',4,'-crf',25,'-b:v',0,web)
 m,v=meta(mp),meta(web)
 assert abs(m['duration']-v['duration'])<.09 and m['codec']=='h264' and v['codec']=='vp9'
 duration=m['duration']
 when={'hover':.5,'intro':.052,'shortcuts':.42,'themes':.47,'preview':.49,'customize':.34,'cancel':.55,'unavailable':.57,'select-one':.67,'text':.84,'image':.84,'link':.84,'attach-text':.84,'attach-link':.84,'files':.84,'folder':.84,'minimal':.54,'idle':.54,'complete-task':.52,'focus':.58,'navigation':.38,'shortcuts':.47}.get(name,.73)
 ff('-ss',round(when*duration,3),'-i',mp,'-frames:v',1,'-c:v','libwebp','-quality',94,poster)
 for path in [mp,web]:
  n=40 if intro else 10
  ff('-i',path,'-vf',f'fps={n/duration},scale=300:-2,tile=5x{n//5}','-frames:v',1,'qa/'+name+path.suffix+'.png')
 Path('qa/'+name+'.json').write_text(json.dumps(dict(mp4=m,webm=v,poster=dict(path=poster.as_posix(),bytes=poster.stat().st_size),raw=src.as_posix()),indent=2))
 print(name,round(duration,2),flush=True)
if __name__=='__main__':
 for name in sys.argv[1:]:process(name)





