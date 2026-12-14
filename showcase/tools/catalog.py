from export import *
import re
context={
'file-actions':'The file menu appears in Favorites. The Windows file picker, Explorer and Properties expose real locations. Copy actions replace the live clipboard.',
'shell-actions':'Shell actions open the real desktop, terminal or elevation prompt outside the isolated profile.',
'paste':'Pasting replaces the live Windows clipboard. The isolated history database cannot restore all clipboard formats.',
'breaks':'A fresh live timer requires 25 uninterrupted minutes for a short break and four rounds for a long break. There is no supported time override in the running build.',
'focus-alert':'The completion alert requires an elapsed focus round. The repeat preference has its own clip.',
'prayer-alert':'The next live scheduled reminder falls outside the capture window. The app uses the system clock.',
'close-process':'Process rows reorder on live samples. The close action could target an unrelated application.',
'system-manager':'The external system window can expose live user and process details outside the staged area.',
'notifications':'The Windows listener shares the signed-in notification history. The bell indicated existing alerts even with previews disabled.',
'preview':'Real notifications share the same feed as existing private alerts. No isolated notification session was available.',
'dismiss':'Clearing the live center would remove existing notifications outside the demo profile.',
'deep-link':'There was no isolated notification target. Opening an existing alert could expose a message or account.',
'mic-popup':'Only a live system microphone mute change triggers this overlay. No isolated input endpoint was available.',
'brightness-popup':'Needs an actual Windows brightness change on a supported panel. No test display was available.',
'bluetooth-popup':'No spare paired Bluetooth accessory was available for a controlled reconnect.',
'tray':'The Windows tray shares the real desktop and shows unrelated application icons.',
'custom-sound':'The native WAV picker opens on live Windows locations, which cannot be isolated by the application profile. Silent footage also cannot demonstrate the preview sound.',
'locations':'The settings list prints the full absolute Windows account path. Opening Add folders also exposes real folders.',
'admin':'Requires restarting the process through the real Windows elevation dialog.',
'install':'The current update check did not offer a newer installer. A real upgrade would replace the running binary.',
'volume':'The volume control changes the shared Windows output device. No dedicated demo endpoint was available.',
'volume-popup':'The HUD responds to shared device volume changes and no dedicated demo endpoint was available.',
'startup':'Startup registration belongs to Windows, outside the separate app profile.',
'launch':'Launching installed desktop applications can reopen personal documents. A dedicated sample executable is required.',
}
aliases={'minimal':'minimal-strip','shelf':'file-drop','selection':'group','transfer':'copy-files','shelf-clear':'clear-files','startup':'autostart','visualizer':'music-bars','waveform':'visualizer','close-process':'close-review','visibility':'page-toggle'}
for k in ['startup','launch','close-process']:context.pop(k)
def build(final=False):
 if Path('tools/notes.json').exists():context.update(json.loads(Path('tools/notes.json').read_text(encoding='utf-8-sig')))
 data=dict(product='WiNotch',version='0.8.3',branch='main',commit='72e60593e2e448276021504bad7870594828133c',features=[])
 lines=['# WiNotch 0.8.3 | Feature inventory','', 'The source column is relative to src. Each row is a recording scenario. P1 denotes the introduction, P2 the primary workflows and P3 supporting controls. Blocked rows have source evidence only unless a runtime observation is noted.','', '| Priority | Feature | Scenario | Source | Capture |','|---|---|---|---|---|']
 for line in Path('tools/list.txt').read_text(encoding='utf-8-sig').splitlines()+['remotion/src/Composition.tsx','intro|WiNotch introduction']:
  if not line:continue
  if '|' not in line:source=line;continue
  key,desc=line.split('|')
  n=aliases.get(key,key)
  item=dict(id=key,title=key.replace('-',' ').title(),description=desc,source=source,priority=1 if key in 'hover search clipboard-search complete-task focus daily-usage idle intro'.split() else (3 if 'settings/' in source else 2))
  info=Path('qa/'+n+'.json')
  if info.exists() and key not in context:
   item.update(json.loads(info.read_text()),status='reviewed' if final else 'encoded',verification='ffprobe + decoded frame samples, both formats' if final else 'metadata',blocker=None)
  else:
   item.update(status='blocked' if key in context else 'pending',blocker=context.get(key),verification='no approved take')
  if key=='intro':data['intro']=item;continue
  data['features'].append(item)
  status=('Blocked. '+item['blocker']) if item['blocker'] else item['status']
  lines.append(f"| P{item['priority']} | {key} | {desc} | {source} | {status} |")
 out=data['features']+[data['intro']]
 data['captureLog']='raw/log.jsonl'
 data['intro']['sources']=['opening','search','clipboard-search','done','focus','daily-usage','idle']
 data['webBytes']=sum(a[k]['bytes'] for a in out if 'mp4' in a for k in ['mp4','webm','poster'])
 Path('manifest.json').write_text(json.dumps(data,indent=2))
 Path('feature-inventory.md').write_text('\n'.join(lines),encoding='utf-8')
 print(len(out)-1, sum('mp4' in a for a in out[:-1]), data['webBytes'],[a['id'] for a in out if a['status']=='pending'])
if __name__=='__main__':build('--final' in sys.argv)


