settings['background']=sys.argv[2]
def test():
 if settings['background']=='light':
  shot('light',lambda:(hover(),nav(5),nav(3),wait(.68)))
 elif settings['background']=='ocean':
  shot('ocean',lambda:(hover(),nav(1),nav(2),wait(.56)))
 else:
  shot('glass',lambda:(hover(),nav(8),wait(.7)))
