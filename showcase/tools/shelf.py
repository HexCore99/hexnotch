exec(Path('tools/core.py').read_text(encoding='utf-8-sig'))
settings['animation']=dict(leave_ms=1500)
def sendfiles():
 move(835,329,.32);wait(.07);u.mouse_event(2,0,0,0,0);wait(.09);move(925,121,.55);wait(.32);u.mouse_event(4,0,0,0,0);wait(.77)
def test():
 hover();nav(6)
 f=sp.Popen([sys.executable,'tools/drop.py'])
 try:
  wait(1)
  shot('file-drop',sendfiles)
  snap('shelfstate')
  shot('group',lambda:(c(526,47),c(445,45),c(376,45)))
  shot('copy-files',lambda:(drag(780,110,1089,328),wait(.9)))
  hover();snap('afterdrop')
  shot('clear-files',lambda:(c(596,47),move(955,166),wait(.85)))
 finally:f.terminate()
