from pathlib import Path
import subprocess as sp,sys,os,time
os.chdir(Path(__file__).resolve().parent)
sys.path.insert(0,'lib')
from PIL import Image,ImageDraw
for name,color,sun in [('moon','#142345','#fff6da'),('rain','#544386','#ffb689')]:
 im=Image.new('RGB',(512,512),color);g=ImageDraw.Draw(im)
 g.ellipse((143,72,369,298),fill=sun)
 for i in range(22):
  y=241+i*12;dx=int(90*(1-i/22)*(1 if i%2 else .65))
  g.rectangle((0,y,512,y+6),fill=color)
  g.line((252-dx,y+6,267+dx,y+6),fill=sun,width=4)
 im.save(name+'.png')
sp.run(['ffmpeg','-loglevel','error','-y','-f','lavfi','-i','aevalsrc=0.024*sin(2*PI*220*t)*(1+sin(8*t))+0.004*sin(2*PI*330*t):d=150:s=24000','tide.wav'],check=True)
player=sp.Popen([r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe','--user-data-dir='+str(Path('../profile/Player').resolve()),'--no-first-run','--no-default-browser-check','--autoplay-policy=no-user-gesture-required','--app='+Path('player.html').resolve().as_uri()])
try:
 time.sleep(6)
 for plan in sys.argv[1:] or ['music']:sp.run([sys.executable,'stage.py',plan],check=True)
finally:
 import ctypes as ct
 user=ct.windll.user32
 @ct.WINFUNCTYPE(ct.c_bool,ct.c_void_p,ct.c_void_p)
 def close(hwnd,unused):
  pid=ct.c_ulong()
  user.GetWindowThreadProcessId(hwnd,ct.byref(pid))
  if pid.value==player.pid and user.IsWindowVisible(hwnd):user.PostMessageW(hwnd,16,0,0)
  return True
 user.EnumWindows(close,0)


