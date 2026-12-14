from export import *
from fractions import Fraction
sys.path.insert(0,'tools/lib')
from PIL import Image,ImageChops,ImageStat,ImageDraw
m=json.loads(Path('manifest.json').read_text())
items=[i for i in [m['intro'],*m['features']] if 'mp4' in i]
sheet=Image.new('RGB',(1200,((len(items)+5)//6)*119),'white')
draw=ImageDraw.Draw(sheet)
for index,item in enumerate(items):
 mp,web,p=(Path(item[k]['path']) for k in ['mp4','webm','poster'])
 for path,kind in [(mp,'mp4'),(web,'webm')]:
  assert path.stat().st_size==item[kind]['bytes']
  assert (item[kind]['width'],item[kind]['height'])==(item['mp4']['width'],item['mp4']['height'])
  if kind=='mp4':
   buf=path.read_bytes()
   assert buf.index(b'moov')<buf.index(b'mdat')
  assert item[kind]['fps']=='60/1',path
 a,b=[Image.open('qa/'+mp.stem+'.'+k+'.png').convert('RGB') for k in ['mp4','webm']]
 error=sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3
 if error>3:print('Check timing',mp,error)
 poster=Image.open(p).convert('RGB')
 assert poster.size==(item['mp4']['width'],item['mp4']['height'])
 poster.thumbnail((198,100))
 x=index%6*200;y=index//6*119
 sheet.paste(poster,(x,y))
 draw.text((x,y+101),mp.stem,fill='black')
sheet.save('qa/posters.png')
print('Checked',len(items),'pairs and posters')
print('Average capture rates',min(float(Fraction(i['mp4']['average'])) for i in items),max(float(Fraction(i['mp4']['average'])) for i in items))

