def test():
 hover()
 for i in [1,2,3,4,5,6,7,8,0]:
  click(819+28*i,246,.44);snap(str(i))
 click(837,55);typein('atlas');snap('q')
 click(1099,246)
 ImageGrab.grab((460,100,1460,960)).save('raw/settings.png')
