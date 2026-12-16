from export import *
from cuts import transfers,cycles
from collections import Counter
version='0.9.6'
previous=json.loads(Path('../manifest.json').read_text())
old={i['id']:i for i in previous['features']}
new={
'mark-switch':('Fan to None to Ribbon','Watch the compact clock while the mark disappears and returns.'),
'ribbon':('Ribbon','Two folds travel across the left side of the clock.'),
'glint':('Glint','Two stars turn at different points in the cycle.'),
'fan':('Fan','Three leaves open and close beside the clock.'),
'preview':('Preview indicators','Hover over each style to preview its motion in Appearance.'),
'customize':('Choose an indicator','Switch between Glint, Fan, None and Ribbon with the live clock visible.'),
'reveal':('Glint on expansion','The mark fades as the clock expands to Search.'),
'return':('Fan on collapse','Leave the notch and watch Fan return to the compact clock.'),
'text':('Drop text','Drag a clipboard note into a Windows text field.'),
'image':('Drop an image','Transfer a 512 × 512 PNG from history into a document.'),
'link':('Drop a link','Insert a URL as inline text.'),
'attach-text':('Attach a note','Hold Ctrl when dragging text to send a UTF-8 text file.'),
'attach-link':('Attach a link','Hold Ctrl while starting a URL drag to send a text file.'),
'files':('Copy a group','Copy both files from one history card.'),
'folder':('Drop a folder','Drag a sample folder to a compatible destination.'),
'cancel':('Cancel a drag','Press Esc over the target to leave its text field empty.'),
'unavailable':('Unavailable file','WiNotch cancels a group transfer when one file is missing.'),
'select-one':('Select one shelf item','Click one file to narrow a group selection.'),
'light':('Light theme','See light fields, cards and charts across three pages.'),
'ocean':('Ocean theme','Follow the Ocean palette through Search, Focus and Prayer Times.'),
}
if Path('qa/hide-indicator.json').exists():new['hide-indicator']=('Hide the mark','Select None to hide the indicator, then bring back Fan.')
if Path('qa/keyboard.json').exists():new['keyboard']=('Keyboard selection','Use Tab, Enter and Space to choose a mark.')
updates='hover shortcuts caps-popup idle themes shape dimensions corners floating-gap updates clipboard-filter clipboard-search clipboard-pin clipboard-pause clipboard-clear clipboard-scroll transfer looping visualizer admin'.split()
missing={
'zen-recovery':('Music timeline recovery','windows/media.rs','The local player reports a valid timeline. Recovery requires repeated missing samples from a supported Zen session.'),
'notification-recovery':('Notification action recovery','windows/toast_activation.rs','Requires a known Windows toast and its activation handler. Existing notification history belongs to the signed-in user.'),
'wallpaper-refresh':('Automatic wallpaper refresh','windows/wallpaper.rs','The backdrop used for capture is a separate window. No change to the actual Windows wallpaper was staged.'),
'desktop-permissions':('Elevated attachment handoff','windows/file_drag/desktop.rs','Transfers were verified at standard integrity. The elevated Explorer handoff needs a separate administrative desktop test.'),
'permission-restart':('Permission restart handshake','windows/startup.rs','A real privilege change launches a UAC prompt outside the capture surface. The restart itself was not staged.'),
'installer':('Setup and single-instance protection','windows/startup.rs','The single-instance lock was observed live. Running Setup would change the installed application and registration. No installer session was recorded.'),
}
def category(n):
 if n in cycles or n in ('hover','idle','preview','customize','mark-switch','hide-indicator','keyboard','reveal','return','looping','visualizer','shortcuts','caps-popup'):return 'ambient-indicator'
 if n in transfers or n.startswith('clipboard-') or n in ('paste','retention'):return 'clipboard'
 return 'other'
def source(n):
 if n in transfers:return 'ui/notch/clipboard/drag.rs'
 if n in ('preview','customize','mark-switch','hide-indicator','keyboard'):return 'ui/settings/appearance.rs'
 if n=='select-one':return 'ui/notch/shelf.rs'
 if n in ('light','ocean'):return 'ui/palette.rs'
 return 'ui/ambient.rs'
def entry(n,key,title,desc,src,action,prior=None):
 report=Path('qa/'+n+'.json')
 if action=='reuse':
  rec={k:prior[k].copy() for k in ['mp4','webm','poster']}
  for r in rec.values():r['path']='../'+r['path']
  rec['raw']='../'+prior['raw']
 elif report.exists():rec=json.loads(report.read_text())
 else:return dict(id=key,title=title,description=desc,source=src,status='pending',category=category(n),action=action)
 rec.update(id=key,title=title,description=desc,source=src,status='reviewed',category='intro' if n=='intro' else category(n),action=action,origin={'add':'new','replace':'updated','reuse':'reused'}[action],version='0.8.3' if action=='reuse' else version,verification='Prior visual review and current file hash match' if action=='reuse' else 'Decoded both streams and inspected sampled frames',blocker=None)
 if action=='replace' and prior and 'mp4' in prior:rec['replaces']='../'+prior['mp4']['path']
 return rec
def build():
 out=[]
 for n,(title,desc) in new.items():
  key='ambient-preview' if n=='preview' else ('drag-'+n if n in transfers else n)
  out.append(entry(n,key,title,desc,source(n),'add'))
 for n,i in old.items():
  if n in updates and (n!='admin' or Path('qa/admin.json').exists()):
   desc={'admin':'Toggle the elevation preference and inspect Restart now without elevating.','clipboard-filter':'Filter links, images and files and return to All.','clipboard-pin':'Pin an image and remove a link.','clipboard-search':'Find Atlas files and notes.','transfer':'Drag three selected files into a second application.'}.get(n,i['description'])
   out.append(entry(n,n,i['title'],desc,i['source'],'replace' if 'mp4' in i else 'add',i))
  elif 'mp4' in i:out.append(entry(n,n,i['title'],i['description'],i['source'],'reuse',i))
  else:
   if n=='admin':i['blocker']='The settings take was obscured by another window. The restored session held the single-instance lock during the retry. UAC was never initiated.'
   out.append(dict(i,action='defer',origin='unrecorded',category=category(n),scope='prior gap'))
 if 'keyboard' not in new:missing['keyboard']=('Keyboard selection','ui/settings/appearance.rs','Another window interrupted the keyboard take and the active instance held the application lock.')
 for key,(title,src,reason) in missing.items():
  out.append(dict(id=key,title=title,description=title,source=src,action='defer',origin='unrecorded',category=category(key),status='blocked',blocker=reason,scope='release delta'))
 intro=entry('intro','intro','WiNotch 0.9.6','A project at the top of your screen','remotion/src/Composition.tsx','replace',previous['intro'])
 intro['shots']=['ribbon','reveal','search','text','image','transfer','focus','customize','fan']
 totals=Counter(i['action'] for i in out)
 sizes={a:{k:sum(i[k]['bytes'] for i in out if i['action']==a and k in i) for k in ['mp4','webm','poster']} for a in ('add','replace','reuse')}
 manifest=dict(product='WiNotch',version=version,commit='2bcf4c3c4e19d59e82c1a753d5d70f2a0e3817bb',baseline='../manifest.json',counts=totals,featureBytes=sizes,intro=intro,features=out)
 Path('manifest.json').write_text(json.dumps(manifest,indent=2,ensure_ascii=False),encoding='utf8')
 lines=['# WiNotch 0.9.6 | Feature inventory','', 'The source paths refer to src. Each row represents a production scenario. Reused clips preserve the demonstrated behavior, with possible earlier black-theme shades, clock times and sample data.','', '| Action | Feature | Demo or limitation | Evidence |','|---|---|---|---|']
 for i in out:
  label='['+i['title']+']('+i['mp4']['path']+')' if 'mp4' in i else i['title']
  lines.append(f"| {i['action']} | {label} | {i.get('blocker') or i['description']} | {i['source']} |")
 Path('feature-inventory.md').write_text('\n'.join(lines),encoding='utf8')
 print(totals,sizes,[i['id'] for i in out+[intro] if i['status']=='pending'])
if __name__=='__main__':build()



