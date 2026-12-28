"""Two independent release-mode test processes; record only aggregate counts and memory.
Pass the compiled Rust test EXE, a NEW QA directory and an excluded directory.
"""
import sys,os,psutil,csv,subprocess,time,tempfile
from pathlib import Path
exe,folder,exclude=[Path(p).resolve() for p in sys.argv[1:4]]
assert exe.is_file() and exe.stem.startswith("aether_desktop-") and exclude.is_dir()
folder.mkdir(exist_ok=False)
with tempfile.TemporaryDirectory(prefix="aether-index-qa-") as tmp:
    data=Path(tmp)
    (data/'qa-only.flag').touch()
    env=dict(os.environ,AETHER_COUNT_DRIVES="1",AETHER_CACHE_BENCH=str(data),AETHER_QA_EXCLUDE=str(exclude))
    for label in ['cold','warm']:
        logfile=folder/(label+'.txt')
        rows=[]
        with logfile.open('w') as log:
            start=time.perf_counter()
            child=subprocess.Popen([str(exe),'cache_benchmark','--ignored','--nocapture'],stdout=log,stderr=subprocess.STDOUT,env=env,creationflags=subprocess.CREATE_NO_WINDOW)
            proc=psutil.Process(child.pid)
            while child.poll() is None:
                try:
                    mem=proc.memory_info()
                    rows.append((round(time.perf_counter()-start,3),round(mem.rss/2**20,2),round(mem.private/2**20,2)))
                except (psutil.NoSuchProcess,psutil.AccessDenied):
                    break
                time.sleep(.05)
            child.wait()
        with (folder/(label+'.csv')).open('w',newline='') as f:
            writer=csv.writer(f)
            writer.writerow(['elapsed','working_set_MiB','private_commit_MiB'])
            writer.writerows(rows)
        print(label,logfile.read_text(),flush=True)
        assert child.returncode==0 and '1 passed' in logfile.read_text() and (data/'file-names-v1.idx').is_file()
        print('peak',max(r[1]for r in rows),'idle',rows[-10],flush=True)