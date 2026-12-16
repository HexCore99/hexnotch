from export import *
import hashlib,csv,re
from fractions import Fraction
sys.path.insert(0,'../tools/lib')
from PIL import Image,ImageDraw,ImageChops,ImageStat
m=json.loads(Path('manifest.json').read_text(encoding='utf8'))
assert len({i['id'] for i in m['features']})==len(m['features'])
baseline=list(csv.DictReader(open('qa/baseline.csv',encoding='utf-8-sig')))
for row in baseline:
 p=Path('..')/row['file']
 assert hashlib.sha256(p.read_bytes()).hexdigest().upper()==row['Hash'],p
for p in re.findall(r'(?:src|href|poster)="([^"]+)"',Path('index.html').read_text(encoding='utf8')):assert Path(p).is_file(),p
r=Path('receipts')
for n,t in [('text','Final review on Friday at 10 AM.'),('link','https://example.org/atlas')]:
 assert (r/(n+'.log')).read_text(encoding='utf-8-sig').strip()==t
 assert next((r/('attach-'+n)).glob('*.txt')).read_bytes()==t.encode()
assert next((r/'image').glob('*.png')).read_bytes()==Path('tools/moon.png').read_bytes()
for p in ('Atlas Brief.txt','Palette.txt'):assert (r/'files'/p).read_text()=='Design studio'
assert (r/'folder/Atlas Research').is_dir() and not (r/'cancel.log').exists()
s=Path('profile/Sample files')
for f in ['Brief.txt','Notes.txt','Outline.txt']:assert (s/f).read_bytes()==(s/'Collected'/f).read_bytes()
a=[m['intro']]+m['features']
active=[]
for i in a:
 if i['action']=='defer':continue
 for k in ('mp4','webm','poster'):assert Path(i[k]['path']).stat().st_size==i[k]['bytes'],i['id']
 if i['action']!='reuse':active.append(i)
assert len(active)==len(list(Path('features').glob('*/*.mp4')))+1
sheet=Image.new('RGB',(900,125*((len(active)+5)//6)),'white')
stats={}
for j,i in enumerate(active):
 n=Path(i['mp4']['path']).stem
 assert Path(i['raw']).is_file()
 im=Image.open(i['poster']['path']).convert('RGB')
 assert im.size==(i['mp4']['width'],i['mp4']['height'])
 im.thumbnail((148,105));x=j%6*150;y=j//6*125
 sheet.paste(im,(x,y));ImageDraw.Draw(sheet).text((x,y+106),n,fill='black')
 g,h=[Image.open('qa/'+n+'.'+k+'.png').convert('RGB') for k in ('mp4','webm')]
 stats[n]=dict(meanGridDifference=round(sum(ImageStat.Stat(ImageChops.difference(g,h)).mean)/3,3),fps=round(float(Fraction(i['mp4']['average'])),2))
sheet.save('qa/posters.png')
print('Passed baseline, paths, posters and receipts',len(active),flush=True)
for i in active:
 assert abs(i['mp4']['duration']-i['webm']['duration'])<.09
 for k,codec in [('mp4','h264'),('webm','vp9')]:
  p=Path(i[k]['path'])
  assert meta(p)==i[k] and i[k]['codec']==codec
  if k=='mp4':
   b=p.read_bytes()
   assert 0<b.find(b'moov')<b.find(b'mdat')
  assert sp.check_output(['ffprobe','-v','error','-show_entries','stream=pix_fmt','-of','csv=p=0',p]).strip()==b'yuv420p'
  ff('-xerror','-threads',4,'-i',p,'-f','null','-')
 if i['id'] in ('ribbon','fan','glint'):
  b=sp.check_output(['ffmpeg','-v','error','-i',i['mp4']['path'],'-vf','fps=10,crop=28:24:72:4','-pix_fmt','gray','-f','rawvideo','-'])
  unique=len(set(b[x:x+672] for x in range(0,len(b),672)))
  assert unique>10
  stats[i['id']]['distinctMarkSamples']=unique
Path('qa/verification.json').write_text(json.dumps(dict(baselineMatched=len(baseline),decodedVideos=2*len(active),transferChecks='passed',assets=stats),indent=2))
print(len(baseline),min(x['fps'] for x in stats.values()),max(x['fps'] for x in stats.values()),max(x['meanGridDifference'] for x in stats.values()))
