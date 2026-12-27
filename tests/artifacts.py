"""Smoke the actual x64 executable and extracted portable package in new directories."""
import os
import sys
import csv
import time
import sqlite3
import hashlib
import shutil
import subprocess
import zipfile
from pathlib import Path
import psutil
from measure_latency import u, key, owns, text

binary,package,out=map(lambda path:Path(path).resolve(),sys.argv[1:4])
assert not any(p.info['name']=='aether-desktop.exe' for p in psutil.process_iter(['name']))
out.mkdir(parents=True,exist_ok=False)
sha=lambda data:hashlib.sha256(data).hexdigest()
digest=sha(binary.read_bytes())

def wait(check,timeout=6):
    limit=time.monotonic()+timeout
    while time.monotonic()<limit:
        if check():return
        time.sleep(.035)
    raise TimeoutError('Aether did not reach the expected state')

def smoke(exe,portable):
    mode='portable' if portable else 'standalone'
    env=os.environ.copy()
    env['AETHER_PROBE_ONLY']='1'
    (exe.parent/'probe-only.flag').touch()
    env['LOCALAPPDATA']=str(out/'local')
    env.pop('WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS',None)
    data=(exe.parent/'data') if portable else (out/'local'/'AetherDesktop')
    assert sha(exe.read_bytes())==digest and not data.exists()
    file=data/'metrics.csv'
    def metrics():
        with file.open(encoding='utf8') as f:
            return {k:float(v) for t,k,v in csv.reader(f)}
    reserved=bool(portable and u.RegisterHotKey(None,313,1,32))
    assert not portable or reserved,'unable to reserve idle Alt+Space for the fallback test'
    proc=None
    try:
        proc=subprocess.Popen([str(exe),'--background','--probe-only','--diagnostics'],cwd=exe.parent,env=env)
        wait(lambda:file.is_file() and 'index_ms' in metrics())
        assert metrics()['probe_only']==1
        expected=2 if portable else 1
        assert metrics()['registered_launcher']==expected
        assert metrics()['registered_switch']==metrics()['registered_emergency']==1
        assert (data/'WebView2').is_dir()
        assert not (data/'WebView2'/'EBWebView'/'DevToolsActivePort').exists()
        h=u.FindWindowW('Tauri Window','Aether Desktop')
        dock=u.FindWindowW('Tauri Window','Aether Dock')
        assert owns(h,proc.pid) and owns(dock,proc.pid)
        assert not u.IsWindowVisible(h) and u.IsWindowVisible(dock)
        print(mode,digest,'PID',proc.pid,'registration',expected,'data path verified',flush=True)
        shortcut=(17,18,32) if portable else (18,32)
        key(*shortcut)
        wait(lambda:u.IsWindowVisible(h) and u.GetForegroundWindow()==h)
        time.sleep(.18)
        text(h,proc.pid,'jsq')
        wait(lambda:'search_raf_ms' in metrics())
        assert u.GetForegroundWindow()==h
        key(*shortcut)
        wait(lambda:not u.IsWindowVisible(h))
        key(17,18,68)
        wait(lambda:u.IsWindowVisible(h))
        time.sleep(.35)
        assert u.GetForegroundWindow()==h
        key(17,18,68)
        wait(lambda:not u.IsWindowVisible(h))
        print(mode,'launcher, search, workspace toggles succeeded',flush=True)
    finally:
        if reserved:u.UnregisterHotKey(None,313)
        if proc and proc.poll() is None:
            if file.exists() and metrics().get('registered_emergency') and owns(u.FindWindowW('Tauri Window','Aether Desktop'),proc.pid):
                key(17,18,16,81)
                proc.wait(5)
            else:
                proc.terminate()
    assert proc.returncode==0
    with sqlite3.connect((data/'aether.sqlite3').as_uri()+'?mode=ro',uri=True) as db:
        assert db.execute("select value from state where key='running'").fetchone()==('0',)
        assert db.execute("pragma quick_check").fetchone()==('ok',)
    shutil.copyfile(file,out/(mode+'.csv'))
    print(mode,'emergency exit=0, running=0, SQLite quick_check=ok',flush=True)
    time.sleep(.8)

with zipfile.ZipFile(package) as z:
    name=package.stem
    assert sorted(z.namelist())==sorted(name+'/'+f for f in ('aether-desktop.exe','portable.flag','README.md','LICENSE','THIRD-PARTY-NOTICES.txt'))
    assert z.testzip() is None
    assert sha(z.read(name+'/aether-desktop.exe'))==digest
    assert z.read(name+'/portable.flag')==b''
    z.extractall(out)
print('portable archive inventory PASS',sha(package.read_bytes()),flush=True)
smoke(out/name/'aether-desktop.exe',True)
single=out/'single'/'aether-desktop.exe'
single.parent.mkdir()
shutil.copy2(binary,single)
smoke(single,False)
assert not (single.parent/'data').exists()
print('PASS package verification')
