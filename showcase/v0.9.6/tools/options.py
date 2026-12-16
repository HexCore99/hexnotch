settings['search_locations']=[]
def test():
 loadpanel(10)
 take('admin',lambda:(a(440,115,1.4),a(440,115,.94)))
 tab(1)
 def toggle():
  a(417,205,1.34);a(338,205,1.25)
 shot('hide-indicator',toggle,(460,0,1000,920))
 def keyboard():
  a(178,205,.38);move(1170,590);wait(.37);key(9);wait(.54);key(13);wait(.83);key(9);wait(.51);key(32);wait(.83)
 shot('keyboard',keyboard,(460,0,1000,920))
