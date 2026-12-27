"""Interactive Windows integration measurement, no screenshots or clipboard use.
Run on an idle test desktop with Aether --diagnostics and default shortcuts.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import csv
import time
from pathlib import Path
import psutil

u=c.windll.user32
u.SetProcessDpiAwarenessContext(c.c_void_p(-4))

class Input(c.Structure):
    _fields_=[("kind",w.DWORD),("pad",w.DWORD),("vk",w.WORD),("scan",w.WORD),
              ("flags",w.DWORD),("tm",w.DWORD),("extra",c.c_void_p),("unused",c.c_uint64)]

def key(*codes):
    # Submit key down and up atomically, with no modifiers already held.
    assert not any(u.GetAsyncKeyState(k)&0x8000 for k in (16,17,18,91,92)), 'Another input is active'
    strokes=[Input(1,0,k,0,0,0,None,0) for k in codes]
    strokes.extend(Input(1,0,k,0,2,0,None,0) for k in reversed(codes))
    inputs=(Input*len(strokes))(*strokes)
    assert u.SendInput(len(inputs),inputs,c.sizeof(Input))==len(inputs)

def owns(hwnd,pid):
    proc=w.DWORD()
    u.GetWindowThreadProcessId(hwnd,c.byref(proc))
    return proc.value==pid

def text(hwnd,pid,query):
    for letter in query:
        assert owns(hwnd,pid) and u.GetForegroundWindow()==hwnd, "Focus changed"
        for flags in (4,6):
            ev=Input(1,0,0,ord(letter),flags,0,None,0)
            assert u.SendInput(1,c.byref(ev),40)==1
        time.sleep(.075)

def run(pid,count,hover=9,combination=(18,32)):
    assert psutil.Process(pid).name().lower()=="aether-desktop.exe"
    main=u.FindWindowW("Tauri Window","Aether Desktop")
    dock=u.FindWindowW("Tauri Window","Aether Dock")
    assert owns(main,pid) and owns(dock,pid)
    assert u.IsWindowVisible(dock) and not u.IsWindowVisible(main)
    queries=["jsq","jisuanqi","计算器","Windows","code","display","工作空间","123+456"]
    times=[]
    for i in range(count+1):
        t=time.perf_counter()
        assert owns(main,pid) and not u.IsWindowVisible(main)
        key(*combination)
        while not (u.IsWindowVisible(main) and u.GetForegroundWindow()==main):
            if time.perf_counter()-t>1.5:
                raise RuntimeError("Launcher activation timeout")
            time.sleep(.001)
        times.append((i,round((time.perf_counter()-t)*1000,4)))
        time.sleep(.14)
        text(main,pid,queries[i%len(queries)])
        time.sleep(.16)
        assert u.GetForegroundWindow()==main
        key(27)
        time.sleep(.22)
        if u.IsWindowVisible(main):
            # A composing IME may consume the first Escape. Never send it
            # to a different foreground window, or repeat an unverified action.
            print('Escape did not dismiss launcher on iteration',i)
            raise RuntimeError('Launcher remained visible; session stopped')
    # Hover the first three application slots without clicking.
    pos=w.POINT()
    u.GetCursorPos(c.byref(pos))
    try:
        for index in range(hover):
            r=w.RECT()
            u.GetWindowRect(dock,c.byref(r))
            dpi=u.GetDpiForWindow(dock)
            x=r.left+round((103+56*(index%3))*dpi/96)
            y=(r.top+r.bottom)//2
            if x>=r.right or not u.IsWindowVisible(dock) or not owns(dock,pid):
                break
            if index:
                actual=w.POINT();u.GetCursorPos(c.byref(actual))
                if (actual.x,actual.y)!=last:
                    print('Pointer moved externally; ending hover pass')
                    pos=actual
                    break
            u.SetCursorPos(x,y)
            last=x,y
            time.sleep(.33)
    finally:
        u.SetCursorPos(pos.x,pos.y)
    return times

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("pid",type=int)
    parser.add_argument("output",type=Path)
    parser.add_argument("--count",type=int,default=24)
    a=parser.parse_args()
    with a.output.open("x",encoding="utf8",newline="") as f:
        writer=csv.writer(f)
        writer.writerow(["iteration_0_is_warmup","keydown_to_visible_foreground_ms"])
        writer.writerows(run(a.pid,a.count))
