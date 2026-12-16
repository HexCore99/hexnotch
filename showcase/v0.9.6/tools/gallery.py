from export import *
from html import escape
m=json.loads(Path('manifest.json').read_text())
items=[i for i in m['features'] if 'mp4' in i]
def video(i):
 return f"""<video controls playsinline muted preload="none" {'loop' if i['id']!='intro' else ''} poster="{i['poster']['path']}" width="{i['mp4']['width']}" height="{i['mp4']['height']}"><source src="{i['mp4']['path']}" type="video/mp4"><source src="{i['webm']['path']}" type="video/webm"></video>"""
def links(i):
 return ' &nbsp; '.join(f'<a href="{i[k]["path"]}" download>{k.upper()}</a>' for k in ('mp4','webm','poster'))
def card(i):
 return f"""<article data-key="{escape(i['source']+' '+i['title']+' '+i['description']+' '+i['origin']+' '+i['category'])}">{video(i)}<h3>{escape(i['description'])}</h3><small>{i['origin'].title()} &nbsp; {i['mp4']['duration']:.1f} s &nbsp; {links(i)}</small></article>"""
Path('index.html').write_text("""<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>WiNotch · Film library</title>
<style>*{box-sizing:border-box}body{background:#f8fafc;color:#131a26;margin:32px auto 80px;padding:0 5%;max-width:1520px;font:16px/1.45 'Segoe UI',sans-serif}header,section{display:flex;justify-content:space-between;align-items:center;gap:20px;flex-wrap:wrap}header{margin-bottom:30px}h1,h2,h3{margin:0;font-weight:600;letter-spacing:-.03em}h1{font-size:32px}h2{font-size:26px}h3{font-size:18px;margin:12px 0 6px}video{width:100%;height:auto;display:block;border-radius:14px;background:#e8edf2}main{max-width:940px;margin:auto;text-align:center}main video{margin-bottom:12px}a{color:#47449c;text-decoration:none}a:hover{text-decoration:underline}small{color:#5e6875;font-size:13px}section{margin:48px 0 22px;border-top:1px solid #d5dce3;padding-top:28px}input{padding:11px 16px;border:1px solid #ccd4de;border-radius:20px;font:inherit;width:min(340px,100%)}div{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(460px,100%),1fr));gap:40px 26px}article{max-width:700px}article video{object-fit:contain}</style>
<header><h1>WiNotch</h1><small>0.9.6 &nbsp; / &nbsp; <a href="feature-inventory.md">Inventory</a> &nbsp; <a href="manifest.json">Manifest</a></small></header><main>"""+video(m['intro'])+'<small>43.3 s &nbsp; 1080p &nbsp; '+links(m['intro'])+'</small></main><section><h2>'+str(len(items))+''' feature demos</h2><input type=search aria-label="Filter videos" placeholder="Filter by feature"></section><div>'''+''.join(map(card,items))+"""</div>
<script>document.querySelector('input').oninput=e=>document.querySelectorAll('article').forEach(a=>{a.hidden=!a.dataset.key.toLowerCase().includes(e.target.value.toLowerCase());if(a.hidden)a.querySelector('video').pause()});document.addEventListener('play',e=>document.querySelectorAll('video').forEach(v=>{if(v!==e.target)v.pause()}),true)</script></html>""",encoding='utf-8')

