exec(Path('tools/music.py').read_text(encoding='utf-8-sig'))
settings['sync_visualizer']=sys.argv[1]=='bars'
def test():
 assert valid()
 hover();nav(7);wait(.45)
 shot('reactive' if settings['sync_visualizer'] else 'looping',lambda:(move(1130,322),wait(3.64)))
