"""Guarded Windows-specific release tests for one disposable copy of Aether.
Stage clicks post messages to this copy's private thumbnail class. Hover moves
the pointer over verified test cards and restores it if untouched. The direct
shortcut test uses the registered key.
"""
import ctypes as c
import sys
from pathlib import Path
import time
from ctypes import wintypes as w
from readback import read,u
from measure_latency import key

root=Path(sys.argv[1]).resolve()
pid=int(sys.argv[2])
mode=sys.argv[3]
info=read(root,'guard')
assert info.get('running')==1 and (root/'portable.flag').exists()
assert any(o['pid']==pid and o['name']=='Aether Desktop' for o in info['windows'])
if mode in ('canvas-settings','canvas-double','canvas-workspaces','canvas-pause'):
    layer=next(wnd for wnd in info['windows'] if wnd['name']=='Aether Canvas' and wnd['visible'] and wnd['pid']==pid)
    h=layer['hwnd']
    name=c.create_unicode_buffer(96)
    u.GetClassNameW(h,name,96)
    assert name.value=='AetherDesktop.Canvas.0.1'
    width=layer['rect'][2]
    factor=layer['dpi']/96
    x,y=round(width/2),round(180*factor)
    msg=0x205
    if mode=='canvas-double':msg=0x203
    elif mode in ('canvas-workspaces','canvas-pause'):
        msg=0x202
        x=width-round((320 if mode=='canvas-workspaces' else 186)*factor)
        y=round(17*factor)
    assert u.PostMessageW(h,msg,0,x+(y<<16))
elif mode=='panel':
    assert info['metrics']['registered_switch']==1
    assert info['settings'].get('switchKey','Ctrl+Alt+D')=='Ctrl+Alt+D'
    key(17,18,68)
elif mode=='direct':
    assert len(info['layouts'])==1 and info['layouts'][0]['shortcut']=='Ctrl+Alt+8'
    assert info['metrics']['registered_direct']==1
    assert all(row[0]=='LayoutProbe' for row in info['layouts'][0]['items'])
    key(17,18,56)
elif mode=='fallback':
    assert info['metrics']['registered_launcher']==2
    key(17,18,32)
elif mode=='occupied':
    assert u.RegisterHotKey(None,204,3,56)
    try:
        print("reserved",flush=True)
        sys.stdin.readline()
    finally:
        u.UnregisterHotKey(None,204)
elif mode in ('wheel','showcard'):
    assert len(info['stage'])==9
    cards=[o for o in info['windows'] if o['visible'] and o['name']=='Aether Stage' and o['pid']==pid]
    assert len(cards)==5
    h=cards[0]['hwnd']
    name=c.create_unicode_buffer(96)
    u.GetClassNameW(h,name,96)
    assert name.value=='AetherDesktop.Stage.0.1'
    if mode=='wheel':
        assert u.PostMessageW(h,0x20a,(-120 if sys.argv[4]=='1' else 120)<<16,0)
    else:
        for msg in (513,514):assert u.PostMessageW(h,msg,int(msg==513),60+(50<<16))
elif mode in ('card','drag','hover','flight','burst','media'):
    many=mode=='media' and sys.argv[4]=='five-groups'
    assert len(info['stage'])==(9 if many else 4)
    assert all(row[0] in ('LayoutProbe','WriterProbe','LabProbe','SlowProbe','PairProbe','EditorProbe','MediaProbe') for row in info['stage'])
    cards=sorted([o for o in info['windows'] if o['visible'] and o['name']=='Aether Stage' and o['pid']==pid],key=lambda o:o['rect'][1])
    assert len(cards)==(5 if many else 2) and all(card['rect'][2]>80 for card in cards)
    card=cards[0 if mode=="media" else int(sys.argv[4])]
    h=card['hwnd']
    name=c.create_unicode_buffer(96)
    u.GetClassNameW(h,name,96)
    assert name.value=='AetherDesktop.Stage.0.1'
    def post(msg,x,y):
        p=w.DWORD()
        u.GetWindowThreadProcessId(h,c.byref(p))
        assert p.value==pid
        assert u.PostMessageW(h,msg,int(msg!=514),x+(y<<16))
    if mode=='hover':
        from PIL import ImageGrab
        import json
        def point():
            p=w.POINT()
            assert u.GetCursorPos(c.byref(p))
            return p.x,p.y
        def rect():
            r=w.RECT()
            assert u.IsWindowVisible(h) and u.GetWindowRect(h,c.byref(r))
            return [r.left,r.top,r.right-r.left,r.bottom-r.top]
        start=point()
        mark=None
        def move(x,y):
            global mark
            if mark is not None:assert point()==mark,'desktop pointer is busy'
            owner=u.GetAncestor(u.WindowFromPoint(w.POINT(x,y)),2)
            assert owner in [entry['hwnd'] for entry in info['windows'] if entry['visible']]
            assert u.SetCursorPos(x,y)
            mark=x,y
        def shot(name,frame):
            x,y,width,height=frame
            assert u.GetAncestor(u.WindowFromPoint(w.POINT(x+width//2,y+height//2)),2)==h
            ImageGrab.grab((x,y,x+width,y+height),all_screens=True).save(root/(name+'.png'))
        try:
            other=cards[1]['rect']
            away=(other[0]+other[2]//2,other[1]+other[3]//2)
            move(*away)
            time.sleep(.26)
            before=rect()
            shot('stage-normal',before)
            x,y,width,height=before
            move(x+width//2,y+height//2)
            samples=[]
            for i in range(29):
                time.sleep(.008)
                samples.append(rect())
            after=rect()
            shot('stage-hover',after)
            move(*away)
            time.sleep(.27)
            end=rect()
            (root/'hover.json').write_text(json.dumps(dict(before=before,after=after,end=end,samples=samples)))
            assert 1.08<after[2]/width<1.105 and after[0]==x and end==before
            assert len(set(v[2] for v in samples))>2
            assert len(read(root,'hover-check')['stage'])==4
        finally:
            if point()==mark:u.SetCursorPos(*start)
        sys.exit(0)
    if mode=='burst':
        for index in range(9):
            post(513,60,50)
            post(514,60,50)
            time.sleep(.070)
        sys.exit(0)
    if mode in ('flight','media'):
        import json
        from PIL import ImageGrab
        scene=next(wnd for wnd in info['windows'] if wnd['name']=='Aether Canvas' and wnd['visible'])
        x,y,width,height=scene['rect']
        known={wnd['hwnd'] for wnd in info['windows']}
        rejects=[]
        def protected():
            passed=[]
            cover=[]
            bands={wnd['hwnd']:wnd['rect'] for wnd in info['windows'] if wnd['name']=='Aether Edge' and wnd['visible']}
            @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
            def guard(handle,_):
                if handle in bands:cover.append(bands[handle])
                if handle==scene['hwnd']:
                    passed.append(True)
                    return False
                if handle not in known and u.IsWindowVisible(handle) and not u.IsIconic(handle):
                    proc=w.DWORD()
                    u.GetWindowThreadProcessId(handle,c.byref(proc))
                    if proc.value==pid:return True
                    r=w.RECT()
                    u.GetWindowRect(handle,c.byref(r))
                    if r.left<x+width and r.right>x and r.top<y+height and r.bottom>y and r.right>r.left and r.bottom>r.top:
                        hidden=w.DWORD()
                        c.windll.dwmapi.DwmGetWindowAttribute(handle,14,c.byref(hidden),4)
                        if not hidden.value:
                            if any(max(r.left,x)>=a and max(r.top,y)>=b and min(r.right,x+width)<=a+ww and min(r.bottom,y+height)<=b+hh for a,b,ww,hh in cover):return True
                            rejects.append([r.left,r.top,r.right-r.left,r.bottom-r.top])
                            return False
                return True
            u.EnumWindows(guard,0)
            return bool(passed)
        def snapshot():
            if not protected():return None
            im=ImageGrab.grab((x,y,x+width,y+height),all_screens=True)
            return im if protected() else None
        if mode=='media':
            import re
            label=sys.argv[4]
            assert re.fullmatch(r'[a-zA-Z0-9_-]+',label)
            if label.startswith(('gif','video','engine-video','image','scene-preview','after-error')):
                # Read only an exposed pixel in this run's native canvas.
                gdi=c.windll.gdi32
                u.GetDC.restype=w.HDC
                u.ReleaseDC.argtypes=[w.HWND,w.HDC]
                gdi.GetPixel.argtypes=[w.HDC,c.c_int,c.c_int]
                gdi.GetPixel.restype=w.DWORD
                points=[w.POINT(x+37,y+offset) for offset in (119,height-230,height-345,425)]
                def owns_point(p):return u.GetAncestor(u.WindowFromPoint(p),2)==scene['hwnd']
                pt=next((p for p in points if owns_point(p)),None)
                def owns():return pt is not None and owns_point(pt)
                samples=[]
                for _ in range(6):
                    if owns():
                        dc=u.GetDC(None)
                        try: color=gdi.GetPixel(dc,pt.x,pt.y)
                        finally:u.ReleaseDC(None,dc)
                        if color!=0xffffffff and owns():samples.append(color)
                    time.sleep(.105)
                with (root/'wall-pixels.jsonl').open('a') as data:
                    print(json.dumps({'name':label,'colorref':samples,'y':pt.y if pt else None}),file=data)
                assert len(samples)>=3,'monitor sample obstructed'
                assert (len(set(samples))>=2)==(label.startswith(('gif','video','engine-video')) and 'paused' not in label), (label,samples)
            for attempt in range(5):
                image=snapshot()
                if image is not None:
                    image.save(root/('media-'+label+'.png'))
                    break
                time.sleep(.1)
            else:
                (root/'media-guard.txt').open('a').write(label+' obstructed '+str(rejects[-1:])+'\n')
            sys.exit(0)
        first=snapshot()
        assert first is not None,'pre-capture obstructed: '+str(rejects[-1:])
        frames=[('before',0,first)]
        start=time.perf_counter()
        post(513,60,50);post(514,60,50)
        limit=start+.18
        time.sleep(.023)
        while time.perf_counter()<limit:
            t=time.perf_counter()
            overlay=u.FindWindowW('AetherDesktop.Flight.0.1',None)
            app=w.DWORD()
            if overlay:u.GetWindowThreadProcessId(overlay,c.byref(app))
            if app.value==pid and u.IsWindowVisible(overlay):
                sample=snapshot()
                if sample is not None:frames.append(('motion',round(1000*(t-start),3),sample))
                time.sleep(.006)
            else: time.sleep(.002)
        time.sleep(.3)
        final=snapshot()
        if final is not None:frames.append(('after',round(1000*(time.perf_counter()-start),3),final))
        if rejects:(root/'occlusion-count.txt').write_text(str(len(rejects)))
        result=[]
        for i,(stage,t,image) in enumerate(frames):
            path='flight-'+str(i).zfill(2)+'.png'
            image.save(root/path)
            result.append(dict(image=path,phase=stage,ms=t,corner=image.getpixel((3,3))))
        (root/'flight.json').write_text(json.dumps(result))
        assert len(result)>=3 and result[-1]['phase']=='after', 'occlusion: '+str(rejects[:3])
        sys.exit(0)
    post(513,60,50)
    if mode=='drag':
        for i in range(12):
            post(512,70+i*25,50)
            time.sleep(.009)
    post(514,360 if mode=='drag' else 60,50)
else:
    raise ValueError('unknown check')
