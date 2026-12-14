exec(Path('tools/core.py').read_text(encoding='utf-8-sig'))
settings['sync_visualizer']=True
def valid():return sp.run(['powershell.exe','-NoProfile','-File','tools/media.ps1']).returncode==0
def test():
 assert valid(),'No demo track'
 hover();nav(7);wait(1);assert valid()
 snap('music')
 shot('playback',lambda:(c(566,74,1.3),c(566,74)))
 assert valid()
 shot('tracks',lambda:(c(605,75,1.26),c(524,75)))
 assert valid()
 shot('seek',lambda:(drag(822,179,1072,179),wait(1.5)))
 assert valid()
 shot('visualizer',lambda:(move(924,119),wait(3.65)))
