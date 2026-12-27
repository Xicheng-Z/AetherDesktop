"""Select the built-in scene's old preview in a disposable test database."""
from pathlib import Path
import sqlite3, json, sys
root,engine=map(lambda v:Path(v).resolve(strict=True),sys.argv[1:])
assert (root/'probe-only.flag').exists() and (root/'portable.flag').exists()
assert (root/'aether-desktop.exe').exists() and not (root/'data').exists()
folder=engine/'projects/defaultprojects/shimmering_particles'
meta=json.loads((folder/'project.json').read_text('utf-8-sig'))
assert meta['type']=='scene'
thumb=(folder/meta['preview']).resolve(strict=True)
assert thumb.parent==folder
(root/'data').mkdir()
with sqlite3.connect(root/'data/aether.sqlite3') as db:
    db.execute('create table state(key text primary key,value text not null)')
    choice=dict(path=str(thumb),engine=False,paused=False,source='Wallpaper Engine',name='QA · 预览')
    db.execute('insert into state values(?,?)',('wallpaper',json.dumps(choice)))
