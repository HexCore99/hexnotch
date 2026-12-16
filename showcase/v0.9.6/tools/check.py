import sys,os,json
from pathlib import Path
os.chdir(Path(__file__).resolve().parents[1])
sys.path.insert(0,'../tools/lib')
from PIL import Image,ImageDraw,ImageChops,ImageStat
rows=[]
for n in sys.argv[1:]:
 if not Path('qa/'+n+'.json').exists():print(n,'pending');continue
 a,b=[Image.open('qa/'+n+'.'+ext+'.png').convert('RGB') for ext in ['mp4','webm']]
 diff=sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3
 if diff>2:print('check matching',n,diff)
 if n=='intro':
  a.thumbnail((1270,1140));rows.append(a);continue
 h=a.height//2
 picks=[0,2,4,5,6,7,9]
 if h>240:picks=[0,2,4,6,8]
 w=1270//len(picks);hh=round(h*w/300)
 row=Image.new('RGB',(1270,hh+16),'white')
 for j,k in enumerate(picks):
  x,y=k%5*300,k//5*h
  row.paste((a if j%2==0 else b).crop((x,y,x+300,y+h)).resize((w,hh)),(j*w,0))
 ImageDraw.Draw(row).text((2,hh),n,fill='black')
 rows.append(row)
if rows:
 sheet=Image.new('RGB',(1270,sum(r.height for r in rows)),'white')
 y=0
 for r in rows:sheet.paste(r,(0,y));y+=r.height
 sheet.save('qa/check.png')
