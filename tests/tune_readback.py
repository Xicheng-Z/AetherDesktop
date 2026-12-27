"""Only aggregate color at exposed pixels of this QA copy's lower background strip."""
from engine_state import u,gdi,owner,uncovered,bounds,w,Path,sys,json,psutil,require,engine_identity,windows
import statistics
root=Path(sys.argv[1]).resolve()
pid=int(sys.argv[2])
require((root/'probe-only.flag').exists() and (root/'portable.flag').exists(),'missing markers')
require(Path(psutil.Process(pid).exe())==root/'aether-desktop.exe','unexpected host')
engine,born=engine_identity()
dedicated,canvases=windows(pid,engine)
require(len(dedicated)==1 and len(canvases)==1,'renderer not ready')
from engine_state import edge_for
edge=edge_for(pid,canvases[0])
require(edge and owner(edge)==pid,'missing Aether edge')
x,y,r,b=bounds(edge)
pts={(int(x+(r-x)*f/100),y+h) for f in [4,8,12,16,20,25,75,80,84,88,92,96] for h in [10,18,26,34] if y+h<b}
dc=u.GetDC(None)
def ours(pt):return u.GetAncestor(u.WindowFromPoint(w.POINT(*pt)),2)==edge and owner(edge)==pid
try:
    colors={pt:gdi.GetPixel(dc,*pt) for pt in uncovered(edge,pts) if ours(pt)}
finally:u.ReleaseDC(None,dc)
samples=[colors[pt]for pt in uncovered(edge,colors) if ours(pt) and colors[pt]!=0xffffffff]
require(len(samples)>=8,'edge obstructed')
print(json.dumps(dict(count=len(samples),median=[statistics.median((v>>shift)&255 for v in samples)for shift in (0,8,16)],pid=engine,born=born)))
