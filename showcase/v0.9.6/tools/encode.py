from export import *
import time
while True:
 for l in Path("raw/log.jsonl").read_text().splitlines():
  n=json.loads(l)['name']
  if n=='test' or Path('qa/'+n+'.json').exists():continue
  process(n)
 if Path("qa/finish").exists():break
 time.sleep(2)
