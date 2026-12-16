from pathlib import Path
import sys,shutil
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'tools/lib'))
from tkinterdnd2 import TkinterDnD,DND_FILES,COPY
import tkinter as tk
base=Path('profile').resolve()/'Sample files'
base.mkdir(exist_ok=True)
files=[base/(n+'.txt') for n in ['Brief','Notes','Outline']]
for f in files:f.write_text(f.stem)
dest=base/'Collected'
dest.mkdir(exist_ok=True)
r=TkinterDnD.Tk();r.overrideredirect(True);r.geometry('480x62+720+300');r.configure(bg='#e8edf2');r.attributes('-topmost',True)
def card(name):
 a=tk.Label(r,text=name,font=('Segoe UI',11),fg='#233043',bg='white',width=28,height=2)
 a.pack(side='left',padx=6,expand=True,fill='x');return a
a=card('Brief, Notes, Outline');b=card('Collected')
a.drag_source_register(1,DND_FILES)
a.dnd_bind('<<DragInitCmd>>',lambda e: (COPY,DND_FILES,tuple(str(p) for p in files)))
def drop(e):
 ps=[Path(v) for v in r.tk.splitlist(e.data)]
 if not all(p in files for p in ps):return 'refuse_drop'
 for p in ps:shutil.copy2(p,dest/p.name)
 b.configure(text=f'Collected   /   {len(ps)} files',bg='#c5f4ea')
 return COPY
b.drop_target_register(DND_FILES);b.dnd_bind('<<Drop>>',drop)
r.after(70000,r.destroy);r.mainloop()

