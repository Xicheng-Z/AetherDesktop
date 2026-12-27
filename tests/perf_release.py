"""Run the shipped binary without developer tools or custom WebView flags."""
import csv,hashlib,json,subprocess,sys,time,shutil,os
from pathlib import Path
import psutil,ctypes as c
from measure_latency import run,key,u,owns
from readback import read

exe,folder,count,duration=sys.argv[1:5]
root=Path(folder).resolve()
assert not any(p.info['name']=='aether-desktop.exe' for p in psutil.process_iter(['name']))
root.mkdir(parents=True,exist_ok=False)
binary=root/'aether-desktop.exe'
shutil.copy2(exe,binary)
(root/'portable.flag').touch()
env=os.environ.copy()
env['AETHER_PROBE_ONLY']='1'
(root/'probe-only.flag').touch()
env.pop('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS',None)
if len(sys.argv)>5:
    env['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS']=sys.argv[5]
# Wait for a quiet desktop before the interactive shortcut benchmark.
def idle_ms():
    data=(c.c_uint*2)(8,0)
    assert u.GetLastInputInfo(c.byref(data))
    return (c.windll.kernel32.GetTickCount()-data[1]) & 0xffffffff
def quiet():
    limit=time.monotonic()+180
    while idle_ms()<13000:
        if time.monotonic()>limit:raise TimeoutError('desktop remains busy')
        time.sleep(1)
probe=Path(os.environ.get('AETHER_PROBE_EXE',root.parent/'LayoutProbe.exe')).resolve()
assert probe.is_file() and probe.name.lower()=='layoutprobe.exe','Set AETHER_PROBE_EXE to the compiled test window'
probes=[]
quiet()
process=subprocess.Popen([str(binary),'--probe-only','--diagnostics','--background'],env=env,cwd=root)
def log(step):
    data=read(root,step)
    with (root/'trace.jsonl').open('a',encoding='utf8') as f:print(json.dumps(data),file=f)
    print(step,data['sha256'],data['running'],data['metrics'],flush=True)
    return data
def check():
    assert process.poll() is None
    data=log('checkpoint')
    assert data['metrics']['probe_only']==1
    assert data['running']==1 and data['metrics']['registered_emergency']==1
    assert data['metrics']['registered_launcher']==1
    assert any(w['pid']==process.pid and w['name']=='Aether Dock' and w['visible'] for w in data['windows'])
def latency(path,n,hover):
    with (root/path).open('x',encoding='utf8',newline='') as f:
        writer=csv.writer(f)
        writer.writerow(['iteration_0_is_warmup','keydown_to_visible_foreground_ms'])
        writer.writerows(run(process.pid,n,hover))
try:
    time.sleep(3)
    check()
    for name in ['WriterProbe','LabProbe','EditorProbe']:
        local=root/(name+'.exe')
        shutil.copy2(probe,local)
        for ext in ('.trace','.guard'):Path(str(local)+ext).touch()
        probes.append((local,subprocess.Popen([str(local)],cwd=root)))
        time.sleep(.41)
    time.sleep(1.25)
    live=log('three-groups')
    assert len(live['stage'])==3 and live['metrics']['stage_unconfirmed']==0
    quiet()
    latency('warm.csv',int(count),18 if int(count)>12 else 9)
    time.sleep(9)
    check()
    subprocess.run([sys.executable,str(Path(__file__).with_name('measure_idle.py')),str(process.pid),str(root/'idle.csv'),'--duration',duration],check=True)
    shutil.copy2(root/'data'/'metrics.csv',root/'metrics.csv')
    offset=(root/'metrics.csv').stat().st_size
    check()
    quiet()
    latency('after-idle-key.csv',0,0)
    time.sleep(.35)
    (root/'after-idle.csv').write_bytes((root/'data'/'metrics.csv').read_bytes()[offset:])
    subprocess.run([sys.executable,str(Path(__file__).with_name('summarize.py')),str(root),str(psutil.cpu_count())],check=True)
finally:
    if process.poll() is None:
        info=log('before-exit')
        if info.get('metrics',{}).get('registered_emergency') and any(w['pid']==process.pid for w in info['windows']):
            key(17,18,16,81)
            process.wait(6)
        else:
            process.terminate()
    try:
        ended=log('exit')
        assert ended['running']==0 and not ended['stage']
    finally:
        for local,child in probes:
            if child.poll() is None: Path(str(local)+'.1.test').write_text('0|finish')
        for local,child in probes:child.wait(4)
