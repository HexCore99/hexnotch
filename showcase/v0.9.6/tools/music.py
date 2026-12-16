settings['sync_visualizer']=sys.argv[1]=='music'
def valid():return sp.run(['powershell.exe','-NoProfile','-File','tools/media.ps1']).returncode==0
def test():
 assert valid()
 hover();nav(7);wait(.54);assert valid()
 shot('visualizer' if settings['sync_visualizer'] else 'looping',lambda:(move(1126,313),wait(4.14)))
