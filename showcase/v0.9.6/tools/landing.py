pages.remove('clipboard');pages.insert(0,'clipboard')
settings['page_order']=pages
def test():
 for name,xy,ctrl,cancel in [
 ('text',(235,119),False,False),('image',(389,117),False,False),('link',(542,119),False,False),
 ('attach-text',(234,119),True,False),('attach-link',(541,116),True,False),
 ('files',(245,202),False,False),('folder',(393,203),False,False),('cancel',(230,119),False,True)]:
  if len(sys.argv)>2 and name not in sys.argv[2:]:continue
  move(1224,265,.22);wait(.76)
  destination(name,xy,ctrl,cancel,True)
  wait(.52)
