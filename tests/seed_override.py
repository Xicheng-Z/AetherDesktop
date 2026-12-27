"""Conflicting local preference for the isolated sync check."""
from pathlib import Path
import sys,sqlite3,json
root,engine=[Path(s).resolve(strict=True) for s in sys.argv[1:]]
assert (root/'probe-only.flag').is_file() and (root/'data/test-wall-config.json').is_file()
project=engine/'projects/defaultprojects/shimmering_particles/project.json'
assert project.is_file()
n=0xcbf29ce484222325
for b in ('parameters\0'+str(project).lower()).encode():
    n=((n^b)*0x100000001b3)&0xffffffffffffffff
with sqlite3.connect(root/'data/aether.sqlite3') as db:
    db.execute('insert into state values(?,?)',('tune.%016x'%n,json.dumps({'count':0.4,'backgroundcolor':'0 1 0'})))
