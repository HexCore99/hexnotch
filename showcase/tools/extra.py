exec(Path('tools/core.py').read_text(encoding='utf-8-sig'))
def test():
 shot('shortcuts',lambda:(key(18,32),wait(1.35),key(18,39),wait(1.3),key(18,37),wait(1.25),key(18,32)))
 move(1150,320);wait(2)
 initial=u.GetKeyState(20)&1
 try:shot('caps-popup',lambda:(key(20),wait(2.3),key(20),wait(1)))
 finally:
  if u.GetKeyState(20)&1!=initial:key(20)
 hover();nav(0);c(298,59);typein('orbit')
 path=files/'Orbit.txt'
 def new():
  wait(.55);path.write_text('Orbit');wait(2.5)
 shot('index',new)
 key(27);wait(.5);nav(6)
 f=sp.Popen([sys.executable,'tools/drop.py'])
 try:
  wait(1)
  shot('shelf',lambda:(drag(835,329,915,135),wait(1)))
  snap('loaded')
  shot('selection',lambda:(c(525,47),c(441,46),c(374,46)))
  shot('transfer',lambda:(drag(778,111,1089,328),wait(1)))
  hover();snap('transferred')
  shot('shelf-clear',lambda:(c(597,46),move(945,160),wait(.85)))
 finally:f.terminate()
