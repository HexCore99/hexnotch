cycles={'ribbon':4.8,'glint':5.6,'fan':4.2}
transfers='text image link attach-text attach-link files folder cancel unavailable'.split()
def group(n):
 if n in cycles or n in ('preview','customize','hover','return','idle','reveal','mark-switch'):return 'ambient-indicator'
 if n in transfers or n.startswith('clipboard-'):return 'clipboard'
 return 'other'
def trim(n):
 if n in cycles:return ['-ss',.42,'-t',cycles[n]]
 if n=='mark-switch':return ['-ss',3.96,'-t',5.28,'-vf','crop=288:108:356:0']
 if n=='intro':return []
 return ['-ss',.36]

