kind=sys.argv[2]
settings['ambient']=kind
def test():
 move(1300,310,.28)
 shot(kind,lambda:wait({'ribbon':3.32,'glint':4.07,'fan':2.75}[kind]),(816,0,288,108))
 if kind=='ribbon':
  shot('hover',lambda:(hover(),wait(.74),move(1130,305),wait(1.1)))
  shot('shortcuts',lambda:(key(18,32),wait(1.3),key(18,39),wait(.95),key(18,37),wait(.92),key(18,32),wait(.53)))
  move(1280,322);wait(2)
  state=u.GetKeyState(20)&1
  try:shot('caps-popup',lambda:(key(20),wait(1.85),key(20),wait(2.56)))
  finally:
   if u.GetKeyState(20)&1!=state:key(20)
 if kind=='glint':
  shot('reveal',lambda:(hover(),wait(2.3)))
 if kind=='fan':
  shot('return',lambda:(hover(),wait(.64),move(1220,310),wait(2.25)))
