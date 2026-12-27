"""Read-only evidence for the isolated built-in Wallpaper Engine test.

No engine commands, window control, screenshots, title logging, or media reads.
Outputs process identity, counts and aggregate changes on exposed Aether pixels.
"""
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import re
import sys
import time

import psutil

u = c.windll.user32
gdi = c.windll.gdi32
kernel = c.windll.kernel32
u.SetProcessDpiAwarenessContext(c.c_void_p(-4))
u.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
u.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
u.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
u.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
u.IsWindowVisible.argtypes = [w.HWND]
u.IsIconic.argtypes = [w.HWND]
u.WindowFromPoint.argtypes = [w.POINT]
u.WindowFromPoint.restype = w.HWND
u.GetAncestor.argtypes = [w.HWND, w.UINT]
u.GetAncestor.restype = w.HWND
u.GetDC.argtypes = [w.HWND]
u.GetDC.restype = w.HDC
u.ReleaseDC.argtypes = [w.HWND, w.HDC]
gdi.GetPixel.argtypes = [w.HDC, c.c_int, c.c_int]
gdi.GetPixel.restype = w.DWORD
ENUM = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
ENGINE_NAMES = {'wallpaper64.exe', 'wallpaper32.exe'}


def require(value, reason):
    if not value:
        raise RuntimeError(reason)


def owner(hwnd):
    pid = w.DWORD()
    u.GetWindowThreadProcessId(hwnd, c.byref(pid))
    return pid.value


def session(pid):
    s = w.DWORD()
    return s.value if kernel.ProcessIdToSessionId(pid, c.byref(s)) else None


def engine_identity():
    here = session(kernel.GetCurrentProcessId())
    require(here is not None, 'no current session')
    found = []
    for proc in psutil.process_iter(['name']):
        if (proc.info['name'] or '').lower() not in ENGINE_NAMES or session(proc.pid) != here:
            continue
        try:
            path = Path(proc.exe())
            if path.parent.name.lower() == 'wallpaper_engine' and path.name.lower() in ENGINE_NAMES:
                found.append((proc.pid, round(proc.create_time() * 1_000_000)))
        except psutil.NoSuchProcess:
            continue
    require(len(found) == 1, 'expected one existing engine in this session')
    return found[0]


def cls(hwnd):
    s = c.create_unicode_buffer(96)
    u.GetClassNameW(hwnd, s, len(s))
    return s.value


def windows(pid, engine):
    prefix = f'AetherLive-{pid}-'
    dedicated, canvases = [], []

    @ENUM
    def each(hwnd, _):
        p = owner(hwnd)
        if p == engine and cls(hwnd) == 'WPEOverlappedWallpaper':
            # Discard every nonmatching title immediately. Only numeric
            # sequence identifiers from our own exact test prefix can escape.
            s = c.create_unicode_buffer(len(prefix) + 1)
            u.GetWindowTextW(hwnd, s, len(s))
            if s.value == prefix:
                s = c.create_unicode_buffer(96)
                u.GetWindowTextW(hwnd, s, len(s))
                m = re.fullmatch(re.escape(prefix) + r'[0-9]+-([0-9]+)', s.value)
                if m:
                    dedicated.append({'hwnd': hwnd, 'sequence': m[1], 'visible': bool(u.IsWindowVisible(hwnd))})
        elif p == pid and cls(hwnd) == 'AetherDesktop.Canvas.0.1' and u.IsWindowVisible(hwnd):
            s = c.create_unicode_buffer(32)
            u.GetWindowTextW(hwnd, s, len(s))
            if s.value == 'Aether Canvas':
                canvases.append(hwnd)
        return True

    require(u.EnumWindows(each, 0), 'window enumeration unavailable')
    return dedicated, canvases


def bounds(hwnd):
    rect = w.RECT()
    require(u.GetWindowRect(hwnd, c.byref(rect)), 'invalid canvas')
    return rect.left, rect.top, rect.right, rect.bottom


def uncovered(canvas, points):
    # Exclude even a transparent topmost overlay ignored by WindowFromPoint.
    valid = set(points)
    reached = []

    @ENUM
    def each(hwnd, _):
        if hwnd == canvas:
            reached.append(True)
            return False
        if u.IsWindowVisible(hwnd) and not u.IsIconic(hwnd):
            rect = w.RECT()
            if not u.GetWindowRect(hwnd, c.byref(rect)):
                return False
            cloaked = w.DWORD()
            c.windll.dwmapi.DwmGetWindowAttribute(w.HWND(hwnd), 14, c.byref(cloaked), 4)
            if not cloaked.value:
                valid.difference_update([(x, y) for x, y in valid
                                         if rect.left <= x < rect.right and rect.top <= y < rect.bottom])
        return True

    u.EnumWindows(each, 0)
    return valid if reached else set()


def edge_for(pid, canvas):
    left,top,right,bottom=bounds(canvas)
    edges=[]
    @ENUM
    def each(hwnd,_):
        if owner(hwnd)==pid and cls(hwnd)=='AetherDesktop.Canvas.0.1' and u.IsWindowVisible(hwnd):
            label=c.create_unicode_buffer(32)
            u.GetWindowTextW(hwnd,label,32)
            if label.value=='Aether Edge':
                x,y,r,b=bounds(hwnd)
                if left==x and right==r and bottom==b and b-y>=56:edges.append(hwnd)
        return True
    u.EnumWindows(each,0)
    return edges[0] if len(edges)==1 else None

def changes(pid, canvas, band=False):
    """Sparse 4x4 grids in the exposed side margins. No image is constructed."""
    geometry = bounds(canvas)
    x, y, r, b = geometry
    width, height = r - x, b - y
    points = {(x + int(width * fx) + i * 11, y + int(height * fy) + j * 13)
              for fx in (0.015, 0.057, 0.944, 0.973)
              for fy in (0.10, 0.22, 0.73, 0.83, 0.913) for i in range(4) for j in range(4)}
    points = {p for p in points if x + 5 < p[0] < r - 5 and y + 90 < p[1] < b - 50}

    if band:
        points = {(x+int(width*fx)+i*11, y+8+j*10)
                  for fx in (0.06,0.16,0.26,0.75,0.85,0.93)
                  for i in range(4) for j in range(4)}
        points = {p for p in points if x<p[0]<r and y<p[1]<b}
    def ours(p):
        return (u.GetAncestor(u.WindowFromPoint(w.POINT(*p)), 2) == canvas
                and owner(canvas) == pid and u.IsWindowVisible(canvas))

    def sample():
        require(owner(canvas) == pid and geometry == bounds(canvas), 'canvas changed')
        allowed = uncovered(canvas, points)
        if not allowed:
            return {}
        values = {}
        dc = u.GetDC(None)
        require(dc, 'no display surface')
        try:
            for pt in sorted(allowed):
                if not ours(pt):
                    continue
                color = gdi.GetPixel(dc, *pt)
                if color != 0xffffffff and ours(pt):
                    values[pt] = color
        finally:
            u.ReleaseDC(None, dc)
        return {pt: values[pt] for pt in uncovered(canvas, values) if pt in values}

    previous = sample()
    pairs = changed = strength = maximum = moving = 0
    for _ in range(6):
        time.sleep(.153)
        current = sample()
        total = 0
        for pt in previous.keys() & current.keys():
            a, b = previous[pt], current[pt]
            delta = sum(abs(((a >> k) & 255) - ((b >> k) & 255)) for k in (0, 8, 16))
            pairs += 1
            changed += int(delta > 0)
            total += delta
            maximum = max(maximum, delta)
        strength += total
        moving += int(total > 0)
        previous = current
    return dict(pairs=pairs, changed=changed, sumAbsRgb=strength,
                maxAbsRgb=maximum, movingIntervals=moving, intervals=6)


def main():
    root = Path(sys.argv[1]).resolve()
    pid, mode = int(sys.argv[2]), sys.argv[3]
    require(mode in ('status', 'sample', 'exit'), 'unsupported check')
    require((root / 'probe-only.flag').is_file() and (root / 'portable.flag').is_file(),
            'missing isolated test markers')
    if mode == 'exit':
        require(not psutil.pid_exists(pid), 'test host has not exited')
    else:
        proc = psutil.Process(pid)
        require(Path(proc.exe()) == root / 'aether-desktop.exe' and '--probe-only' in proc.cmdline(),
                'unexpected test host')
    engine, born = engine_identity()
    dedicated, canvases = windows(pid, engine)
    result = dict(pid=engine, bornUs=born, count=len(dedicated), dedicated=dedicated)
    if mode == 'sample':
        require(len(dedicated) == 1 and dedicated[0]['visible'], 'no dedicated renderer')
        require(len(canvases) == 1, 'expected a single test canvas')
        result['surface']='canvas'
        result['delta'] = changes(pid, canvases[0])
        if result['delta']['pairs']<40:
            edge=edge_for(pid,canvases[0])
            if edge:
                result['unobstructedCanvasPairs']=result['delta']['pairs']
                result['surface']='edge'
                result['delta']=changes(pid,edge,True)
        require((engine, born) == engine_identity(), 'engine changed during sampling')
        require(windows(pid, engine) == (dedicated, canvases), 'source changed during sampling')
    print(json.dumps(result))


if __name__ == '__main__':
    main()
