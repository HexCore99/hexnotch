exec(Path('tools/panels.py').read_text(encoding='utf-8-sig'))
exec(Path('tools/shelf.py').read_text(encoding='utf-8-sig'))
settings['recent_apps']=[str(files/'AtlasPad.exe')]
def test():
 hover();c(278,54);typein('atlas');wait(.65)
 shot('recent',lambda:(c(515,94),c(515,94)))
 shot('edit-query',lambda:(c(353,55,.38),typein(' notes'),wait(.7),key(17,8),wait(.9),key(27)))
 nav(6);f=sp.Popen([sys.executable,'tools/drop.py'])
 try:
  wait(1);sendfiles()
  def select():
   u.keybd_event(17,0,0,0)
   try:c(213,112);c(396,108)
   finally:u.keybd_event(17,0,2,0)
  shot('multi-select',select)
  shot('remove-file',lambda:(c(335,78),move(943,178),wait(.75)))
 finally:f.terminate()
 nav(4);wait(1.7)
 shot('close-review',lambda:(c(602,134),move(933,201),wait(1)))
 nav(1);wait(.6);nav(10);move(610,310);wait(2.1);tab(5)
 take('page-toggle',lambda:(a(442,125),a(442,272),wait(.6)))
