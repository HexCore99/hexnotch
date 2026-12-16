def test():
 hover();nav(5)
 f2.unlink()
 try:
  def missing():
   move(791,195);wait(.38);u.mouse_event(2,0,0,0,0);wait(.17);move(920,133,.65);wait(.46);u.mouse_event(4,0,0,0,0);wait(1)
  shot('unavailable',missing)
 finally:f2.write_text('Design studio')
 nav(6)
 p=sp.Popen([sys.executable,'tools/drop.py'])
 try:
  wait(1)
  move(835,329,.32);wait(.07);u.mouse_event(2,0,0,0,0);wait(.09);move(925,121,.55);wait(.32);u.mouse_event(4,0,0,0,0);wait(.77)
  shot('select-one',lambda:(c(530,47),c(302,104),wait(.48)))
  c(530,47)
  shot('transfer',lambda:(drag(780,110,1089,328),wait(.94)))
 finally:p.terminate();p.wait()
settings['animation']=dict(leave_ms=1500)
