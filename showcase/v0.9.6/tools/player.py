from pathlib import Path
import subprocess as sp,sys,os,time
os.chdir(Path(__file__).resolve().parent)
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



