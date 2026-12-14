def test():
 hover();click(1099,246);move(620,230);wait(1.9)
 for i in [0,1,2,3,4,5,6,7,8,11,12]:
  click(600,235+39*i,.46)
  im=ImageGrab.grab((460,100,1460,960))
  im.resize((500,430)).save('raw/p'+str(i)+'.png')
