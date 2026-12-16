import io
db.execute('delete from items')
db.execute('delete from history')
note='Final review on Friday at 10 AM.'
link='https://example.org/atlas'
f1=files/'Atlas Brief.txt'
f2=files/'Palette.txt'
folder=files/'Atlas Research'
for i,value in enumerate([note,Path('tools/moon.png'),link,[f1,f2],[folder],'Midnight blue','Typography','Paper stock','Design review','Atlas Research','Motion tests','Atlas Notes']):
 db.execute('insert into history values(?,?,0)',(1+i,1+i))
 if isinstance(value,Path):db.execute('insert into items(id,png) values(?,?)',(1+i,value.read_bytes()))
 elif isinstance(value,list):db.execute('insert into items(id,paths) values(?,?)',(1+i,json.dumps([list(map(ord,str(p))) for p in value])))
 else:db.execute('insert into items(id,text_value) values(?,?)',(1+i,value))
db.commit();db.close()
def c(x,y,s=.74,b=2):click(x+560,y,s,b)
def nav(i):c(259+28*i,246)
def drag(x,y,X,Y):
 move(x,y);wait(.19);u.mouse_event(2,0,0,0,0);wait(.14);move(X,Y,.91);wait(.18);u.mouse_event(4,0,0,0,0);wait(.52)
def tab(i):click(600,235+39*i,.5)
def a(x,y,s=.6):click(460+x*2,100+y*2,s)
def slide(x,y,X,Y=None):drag(460+x*2,100+y*2,460+X*2,100+(Y or y)*2)
panel=(460,100,1000,860)
def take(name,fn):
 assert ImageGrab.grab((545,176,546,177)).getpixel((0,0))[0]<65
 shot(name,fn,panel)
def panelgrab(name):ImageGrab.grab((460,100,1460,960)).save('raw/'+name+'.png')
def loadpanel(i):
 hover();nav(10);move(622,230);wait(1.9);tab(i)
def destination(name,coord,ctrl=False,cancel=False,show=False):
 p=sp.Popen(['tools/Board.exe',name])
 try:
  wait(.65)
  def perform():
   if show:hover();wait(.24)
   x,y=coord
   move(x+560,y,.68);wait(.38)
   if ctrl:u.keybd_event(17,0,0,0)
   try:
    u.mouse_event(2,0,0,0,0);wait(.18)
    move(x+568,y+27,.33);wait(.21)
    move(970,398,1.22);wait(.32)
    if cancel:key(27);wait(.28)
   finally:
    u.mouse_event(4,0,0,0,0)
    if ctrl:u.keybd_event(17,0,2,0)
   wait(.42);move(1166,450,.51)
  shot(name,perform,(560,0,800,520))
  print(name,Path('receipts',name+'.log').exists(),flush=True)
 finally:p.terminate();p.wait()
