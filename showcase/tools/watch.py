from export import *
import time
for i in range(260):
 for line in Path('raw/log.jsonl').read_text().splitlines():
  name=json.loads(line)['name']
  if name.startswith('test') or Path('qa/'+name+'.json').exists():continue
  try:process(name)
  except Exception as e:print(e,flush=True)
 time.sleep(3)
