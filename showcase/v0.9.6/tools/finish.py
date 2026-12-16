settings['search_locations']=[]
def scroll():
 move(1086,637);u.mouse_event(2048,0,0,-480,0);wait(.74)
def test():
 loadpanel(1)
 scroll()
 take('corners',lambda:(slide(185,369,240),slide(337,369,410)))
 a(425,233);scroll()
 panelgrab('gapcheck')
 take('floating-gap',lambda:(slide(149,369,305),slide(305,369,230)))
 tab(10)
 panelgrab('permissions')
