"""Read-only check of an isolated Aether run on Windows x64.
Only reports Aether's windows, probes next to the selected copy and sanitized
workspace geometry. Will not operate on windows or expose personal titles.
"""
import argparse
import csv
import ctypes as c
from ctypes import wintypes as w
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path
import sqlite3
import psutil

u=c.windll.user32
u.SetProcessDpiAwarenessContext(c.c_void_p(-4))
u.GetForegroundWindow.restype=w.HWND
u.GetWindowThreadProcessId.argtypes=[w.HWND,c.POINTER(w.DWORD)]
u.GetWindowRect.argtypes=[w.HWND,c.POINTER(w.RECT)]
for fn in [u.IsWindowVisible,u.IsZoomed,u.IsIconic,u.GetDpiForWindow]:
    fn.argtypes=[w.HWND]

def read(directory, note):
    start=directory/'aether-desktop.exe'
    root=directory.resolve()
    allowed={start.name.lower():'aether'}
    for file in directory.glob('*Probe*.exe'):
        if file.with_name(file.name+'.trace').exists():
            allowed[file.name.lower()]=file.stem
    procs={}
    for p in psutil.process_iter(['pid','name']):
        name=(p.info['name'] or '').lower()
        if name in allowed:
            try:
                if Path(p.exe()).parent.resolve()==root:
                    procs[p.pid]=allowed[name]
            except (psutil.NoSuchProcess,psutil.AccessDenied):
                pass
    windows=[]
    @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
    def each(h,_):
        pid=w.DWORD()
        u.GetWindowThreadProcessId(h,c.byref(pid))
        if pid.value not in procs: return True
        name=procs[pid.value]
        title=c.create_unicode_buffer(256)
        u.GetWindowTextW(h,title,256)
        if name=='aether':
            if title.value not in ('Aether Dock','Aether Desktop','Aether Stage','Aether Flight','Aether Canvas','Aether Edge','Aether Media','Aether Header'):return True
            name=title.value
        elif name=='BackdropProbe' and title.value=='Aether Test Backdrop':pass
        elif not title.value.startswith('Aether Layout Probe '):return True
        r=w.RECT()
        if u.GetWindowRect(h,c.byref(r)):
            windows.append(dict(name=name,pid=pid.value,hwnd=h,active=h==u.GetForegroundWindow(),
                visible=bool(u.IsWindowVisible(h)),dpi=u.GetDpiForWindow(h),
                zoom=bool(u.IsZoomed(h)),iconic=bool(u.IsIconic(h)),
                rect=[r.left,r.top,r.right-r.left,r.bottom-r.top]))
        return True
    u.EnumWindows(each,0)
    screen=w.RECT()
    if u.SystemParametersInfoW(48,0,c.byref(screen),0):
        # SPI_GETWORKAREA reads geometry only. No shell lookups or commands.
        area=[screen.left,screen.top,screen.right-screen.left,screen.bottom-screen.top]
    else:area=[]
    hits=[]
    h=u.GetSystemMetrics(1)
    for x in (30,u.GetSystemMetrics(0)//2,u.GetSystemMetrics(0)-30):
        owner=u.GetAncestor(u.WindowFromPoint(w.POINT(x,h-18)),2)
        hits.append(next((v['name'] for v in windows if v['hwnd']==owner),'outside'))
    db=directory/'data'/'aether.sqlite3'

    obj=dict(utc=datetime.now(timezone.utc).isoformat(),step=note,windows=windows,
             sha256=hashlib.sha256(start.read_bytes()).hexdigest())
    obj['workArea']=area
    obj['bottomHit']=hits
    if db.exists():
        with sqlite3.connect(db.as_uri()+'?mode=ro',uri=True,timeout=2) as conn:
            state={k:json.loads(v) for k,v in conn.execute('SELECT key,value FROM state')}
            obj['usage']=conn.execute('SELECT coalesce(sum(count),0) FROM usage').fetchone()[0]
        obj['running']=state.get('running')
        profile=state.get('profile',{})
        def slot(win):
            path=Path(win['app']['path'])
            assert path.parent.resolve()==root and path.name.lower() in allowed and 'probe' in path.name.lower(), 'Non-test workspace detected'
            return [path.stem,win['hwnd'],*map(win['rect'].get,'xywh'),win['maximized'],win['minimized']]
        obj['layouts']=[{'index':i,'shortcut':sp.get('directKey') or sp.get('shortcut',0),
            'quiet':sp['quiet'],'items':list(map(slot,sp['windows']))} for i,sp in enumerate(profile.get('spaces',[]))]
        obj['stage']=list(map(slot,state.get('stage') or []))
        obj['undo']=list(map(slot,(state.get('undo') or {}).get('windows',[])))
        obj['pins']=[allowed.get(Path(v['path']).name.lower(),'other') for v in profile.get('pins',[])]
        obj['settings']={k:v for k,v in profile.get('settings',{}).items() if k!='monitor'}
    log=directory/'data'/'metrics.csv'
    if log.is_file():
        with log.open(encoding='utf8') as f:
            obj['metrics']={k:float(v) for _,k,v in csv.reader(f) if k in
                {'engine_width','engine_height','wall_crop_width','wall_crop_height','wall_1to1','engine_open','engine_closed','header_composite','desktop_return','flight_media','wall_layers','wall_loaded','wall_entries','wall_released','probe_only','flight_started','flight_finished','flight_wallpaper','desktop_bands','auto_added','auto_groups','verified_windows','skipped_windows','requested_launches','cancelled','registered_direct','registered_emergency','registered_launcher','registered_switch','menu_sources','restore_ms','undo_ms','stage_previews','stage_verified','stage_unconfirmed','stage_dispatch_ms','stage_restored','stage_pending','index_ms','direct_switch'}}
    return obj

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory',type=Path)
    parser.add_argument('step')
    parser.add_argument('--output',type=Path)
    args=parser.parse_args()
    result=read(args.directory.resolve(),args.step)
    if args.step in ("stage-start","stage-switch") and len(result.get('stage',[]))==4:
        from PIL import ImageGrab
        cards=sorted([w for w in result["windows"] if w["name"]=="Aether Stage" and w["visible"]],key=lambda o:o['rect'][1])
        for index,card in enumerate(cards):
            x,y,width,h=card["rect"]
            if width<60: continue
            # Never grab surrounding desktop content. Only test cards.
            assert u.GetAncestor(u.WindowFromPoint(w.POINT(x+width//2,y+h//2)),2)==card["hwnd"]
            ImageGrab.grab((x,y,x+width,y+h),all_screens=True).save(args.directory/f"{args.step}-{index}.png")
    if args.step in ("demo-pair","demo-solo"):
        # An opaque, non-activating test backdrop shields other applications.
        # Only capture if every visible intersecting top-level window above
        # that backdrop belongs to this exact test directory.
        from PIL import ImageGrab
        scene=next(o for o in result['windows'] if o['name']=='BackdropProbe' and o['visible'])
        known={o['hwnd'] for o in result['windows']}
        x,y,width,h=scene['rect']
        passed=[]
        obstructions=[]
        @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
        def guard(hwnd,_):
            if hwnd==scene['hwnd']:
                passed.append(True)
                return False
            if hwnd not in known and u.IsWindowVisible(hwnd) and not u.IsIconic(hwnd):
                rect=w.RECT()
                u.GetWindowRect(hwnd,c.byref(rect))
                if rect.left<x+width and rect.right>x and rect.top<y+h and rect.bottom>y and rect.right>rect.left and rect.bottom>rect.top:
                    hidden=w.DWORD()
                    c.windll.dwmapi.DwmGetWindowAttribute(hwnd,14,c.byref(hidden),4)
                    if not hidden.value:
                        # Exclude even the shadows of foreign windows. Do not
                        # read their titles or store pixels from those areas.
                        obstructions.append((rect.left-32,rect.top-32,rect.right+32,rect.bottom+32))
            return True
        u.EnumWindows(guard,0)
        result['occlusions']=len(obstructions)
        marks=[o for o in result['windows'] if o['name'] in ('Aether Stage','Aether Dock') and o['visible']]
        on_top=all(u.GetAncestor(u.WindowFromPoint(w.POINT(px+ww//2,py+hh//2)),2)==o['hwnd'] for o in marks for px,py,ww,hh in [o['rect']])
        if passed and on_top and len(marks)==3 and len(result['stage'])==4:
            # A full capture may be obstructed by an always-on-top overlay.
            # Allow a narrower contiguous view if it still includes both
            # the cards and the front windows. Never stitch separate areas.
            choices=[(x,y,x+width,y+h)]
            for left,top,right,bottom in obstructions:
                candidates=[]
                for a,b,r,d in choices:
                    if a>=right or b>=bottom or left>=r or top>=d:
                        candidates.append((a,b,r,d))
                    else:
                        candidates.extend([(a,b,left,d),(a,b,r,top),(a,bottom,r,d)])
                choices=list(set(t for t in candidates if t[2]-t[0]>.72*width and t[3]-t[1]>.68*h))
            if choices:
                bounds=max(choices,key=lambda t:(t[2]-t[0])*(t[3]-t[1]))
                result['capture']=bounds
                ImageGrab.grab(bounds,all_screens=True).save(args.directory/(args.step+'.png'))
    if args.output:
        with args.output.open('a',encoding='utf8') as f:
            print(json.dumps(result,ensure_ascii=False),file=f)
    print(args.step, 'running',result.get('running'),'usage',result.get('usage'))
    for a in result['windows']:
        print(a['name'],a['hwnd'],a['rect'],'active' if a['active'] else '', 'max' if a['zoom'] else '', 'min' if a['iconic'] else '', 'hidden' if not a['visible'] else '')
    for key in ['layouts','undo','pins','metrics']:
        print(key,result.get(key))
