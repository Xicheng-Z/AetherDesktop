"""Capture only the guarded test canvas title strip or Aether's own card."""
import json, sys, ctypes as c
from ctypes import wintypes as w
from pathlib import Path
from PIL import ImageGrab
from readback import read, u
root=Path(sys.argv[1]).resolve()
data=read(root,'strip')
assert data['metrics']['probe_only']==1 and (root/'probe-only.flag').exists()
def layer(name):
    return next(x for x in data['windows'] if x['name']==name and x['visible'])
canvas=layer('Aether Canvas')
bar=layer('Aether Header')
assert bar['pid']==canvas['pid'] and bar['rect'][:3]==canvas['rect'][:3]
assert u.GetWindowLongW(bar['hwnd'],-20)&0x80000 # WS_EX_LAYERED
def capture(item,behind,output):
    x,y,width,height=item['rect']
    def clear():
        found=[]
        @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
        def visit(h,_):
            if h==behind['hwnd']:
                found.append(True)
                return False
            if h==item['hwnd'] or not u.IsWindowVisible(h) or u.IsIconic(h):return True
            r=w.RECT()
            if not u.GetWindowRect(h,c.byref(r)):return False
            if min(x+width,r.right)>max(x,r.left) and min(y+height,r.bottom)>max(y,r.top):
                hidden=w.DWORD()
                c.windll.dwmapi.DwmGetWindowAttribute(w.HWND(h),14,c.byref(hidden),4)
                if not hidden.value:return False
            return True
        u.EnumWindows(visit,0)
        return bool(found)
    if clear():
        image=ImageGrab.grab((x,y,x+width,y+height),all_screens=True)
        if clear():
            image.save(root/output)
            return image
    return None
image=capture(bar,canvas,'header.png')
sample={'height':bar['rect'][3],'layered':True,'guardedCapture':bool(image)}
if image:
    pixel=image.getpixel((image.width//2,image.height//2))
    sample['center']=pixel
    if sys.argv[2]=='photo':assert abs(pixel[0]-255)<8 and abs(pixel[1]-181)<8 and abs(pixel[2]-41)<8, pixel
if sys.argv[2]=='empty':
    import time
    hwnd=bar['hwnd']
    pos=40+(26<<16)
    assert u.PostMessageW(hwnd,0x200,0,pos)
    time.sleep(.16)
    sample['hover']=capture(bar,canvas,'hover.png') is not None
    assert u.PostMessageW(hwnd,0x202,0,pos)
else:
    card=layer('Aether Stage')
    sample['card']=capture(card,card,'card.png') is not None
(root/'header.json').write_text(json.dumps(sample))
print(json.dumps(sample))
