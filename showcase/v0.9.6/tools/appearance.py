def test():
 loadpanel(1)
 def previews():
  for x in (355,515,676):move(460+x,526);wait(1.68)
 shot('preview',previews,(460,0,1000,920))
 def choose():
  for x in (515,676,833,355):click(460+x,516,1)
 shot('customize',choose,(460,0,1000,920))
 shot('themes',lambda:(a(282,146),a(314,146),a(441,146),a(218,146)),(460,0,1000,920))
 take('dimensions',lambda:(slide(152,313,217),slide(320,313,392)))
 a(283,279);a(448,278)
 take('shape',lambda:(a(425,246),a(364,246),wait(.68)))
 move(1086,637);u.mouse_event(2048,0,0,-360,0);wait(.75)
 panelgrab('corners')
 a(425,246);wait(.48);move(1086,637);u.mouse_event(2048,0,0,-480,0);wait(.8)
 panelgrab('floating')
 tab(12)
 take('updates',lambda:(a(412,102),move(1100,361),wait(1.1)))
