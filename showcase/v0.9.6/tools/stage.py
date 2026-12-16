import sys,os,ctypes as ct,tkinter as tk,subprocess as sp,time,json,datetime,sqlite3,winreg,math
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'tools/lib'))
from PIL import ImageGrab
u=ct.windll.user32
u.SetProcessDPIAware()
root=Path(__file__).resolve().parents[1]
os.chdir(root)
w,h=[u.GetSystemMetrics(i) for i in range(2)]
print(w,h,flush=True)
d=root/'profile'/'wi-notch'
d.mkdir(exist_ok=True,parents=True)
files=root/'profile'/'Creative Studio'/'Projects'/'Spring Collection'/'Production'/'Documents'
(files/'Atlas Research').mkdir(parents=True,exist_ok=True)
for name in ['Atlas Brief','Atlas Notes','Atlas Schedule','Review','Storyboard','Palette','Design System','Brand Guide']:
 (files/(name+'.txt')).write_text('Design studio')
apps=[r'C:\Windows\System32'+'/' +a+'.exe' for a in ['notepad','calc','cmd']]
def save(name,obj): (d/(name+'.json')).write_text(json.dumps(obj))
pages='search pomodoro prayer_times screen_time task_manager clipboard file_shelf music'.split()
settings=dict(open_on_startup=False,page_order=pages,hidden_pages=[],search_locations=[str(files)],recent_apps=apps[:2],search_favorites=[str(files/i) for i in ['Atlas Brief.txt','Atlas Research','Palette.txt']],pomodoro_session_names=['Design','Writing','Research'],prayer_reminders=dict(before=False,at_start=False),popups=dict(notifications=False))
day=lambda n:str(datetime.date.today()-datetime.timedelta(n))
save('calendar-tasks',{day(0):[dict(text='Review sketches',done=False),dict(text='Share brief',done=False)]})
save('pomodoro-focus',{day(i):dict(Design=n*60,Writing=15*60) for i,n in enumerate([48,106,36,85,25,64,40])})
save('screen-time',{day(i):{a:dict(active=n*(50-j*15),background=n*25) for j,a in enumerate(apps)} for i,n in enumerate([80,135,70,95,42,60,88])})
db=sqlite3.connect(d/'clipboard-history.sqlite3')
db.executescript('drop table if exists history;drop table if exists items;create table history(id INTEGER PRIMARY KEY, position INTEGER,pinned INTEGER);create table items(id INTEGER PRIMARY KEY,text_value TEXT,paths TEXT,png BLOB,dib_v5 BLOB,dib BLOB);')
for i,t in enumerate(['Paper stock','https://example.org','Typography','Motion tests','Atlas Research','Midnight blue','https://example.com','Atlas Brief','Design review','Atlas Notes']):
 db.execute('insert into history values(?,?,0)',(i+1,i+1))
 db.execute('insert into items(id,text_value) values(?,?)',(i+1,t))
exec(Path('tools/data.py').read_text(encoding='utf-8-sig'))
def wait(s):
 end=time.perf_counter()+s
 while time.perf_counter()<end:
  bg.update();time.sleep(.004)
def move(x,y,t=.54):
 p=ct.wintypes.POINT();u.GetCursorPos(ct.byref(p))
 start=time.perf_counter()
 while True:
  f=min(1,(time.perf_counter()-start)/t);r=(1-math.cos(f*math.pi))/2
  u.SetCursorPos(round(p.x+(x-p.x)*r),round(p.y+(y-p.y)*r))
  if f==1:break
  wait(.006)
def click(x,y,s=.85,b=2):
 move(x,y);wait(.12);u.mouse_event(b,0,0,0,0);wait(.10);u.mouse_event(b*2,0,0,0,0);wait(s)
def key(*codes):
 for i in codes:u.keybd_event(i,0,0,0)
 wait(.045)
 for i in reversed(codes):u.keybd_event(i,0,2,0)
def typein(t):
 for c in t:key(ord(c.upper()));wait(.095)
def snap(name):
 wait(.25);ImageGrab.grab((w//2-400,0,w//2+400,400)).save('raw/'+name+'.png')
def shot(name,actions,box=None,fps=60):
 x,y,a,b=box or (w//2-400,0,800,400)
 if not box: assert ImageGrab.grab((600,312,601,313)).getpixel((0,0))==(232,237,242), 'Backdrop interrupted'
 path='raw/'+name+'.mkv'
 assert not Path(path).exists()
 proc=sp.Popen(f'ffmpeg -loglevel error -f gdigrab -draw_mouse 1 -framerate {fps} -offset_x {x} -offset_y {y} -video_size {a}x{b} -i desktop -c:v libx264rgb -preset ultrafast -crf 0 -fps_mode passthrough {path}'.split(),stdin=sp.PIPE)
 try:
  wait(1.15);actions();wait(1.45)
 finally:
  proc.communicate(b'q')
  with open('raw/log.jsonl','a') as out:print(json.dumps(dict(name=name,code=proc.returncode,region=[x,y,a,b],fps=fps)),file=out)
def hover():move(w//2,14);wait(1.1)
def test():
 shot('test',hover)
 snap('expanded')
if __name__=='__main__':
 import ctypes.wintypes
 assert (w,h)==(1920,1080);bg=tk.Tk();bg.overrideredirect(True);bg.geometry(f'{w}x{h}+0+0');bg.configure(bg='#e8edf2');bg.attributes('-topmost',True);bg.update();bg.attributes('-topmost',False);bg.lift()
 pos=ct.wintypes.POINT();u.GetCursorPos(ct.byref(pos))
 reg=winreg.OpenKey(winreg.HKEY_CURRENT_USER,r'Software\Microsoft\Windows\CurrentVersion\Run',0,winreg.KEY_QUERY_VALUE|winreg.KEY_SET_VALUE)
 try:old=winreg.QueryValueEx(reg,'wi-notch')
 except FileNotFoundError:old=None
 def restore():
  if old:winreg.SetValueEx(reg,'wi-notch',0,old[1],old[0])
  else:
   try:
    if winreg.QueryValueEx(reg,'wi-notch')[0].strip(chr(34)).lower()==str(root.parent.parent/'target/debug/wi-notch.exe').lower():winreg.DeleteValue(reg,'wi-notch')
   except FileNotFoundError:pass
 try:
  plan=Path('tools',sys.argv[1]+'.py') if len(sys.argv)>1 else None
  if plan:exec(plan.read_text(encoding='utf-8-sig'))
  save('settings',settings)
  u.SetCursorPos(w//2+180,320);wait(.4)
  app=sp.Popen([root.parent.parent/'target/debug/wi-notch.exe'],env=dict(os.environ,LOCALAPPDATA=str(d.parent)))
  try:
   wait(2.4);restore();assert app.poll()==None, 'Close the active WiNotch instance first'
   test()
  finally:
   app.terminate();app.wait()
 finally:
  restore();bg.destroy();u.SetCursorPos(pos.x,pos.y)




