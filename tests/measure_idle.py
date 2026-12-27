"""Sample Aether's entire process tree. Python 3.11+, psutil >= 7.0.
No screenshots, file paths, application names, window titles or input are recorded.
"""
import argparse
import csv
import time
from pathlib import Path
import statistics as stats
import psutil

MiB=1024**2

def sample(root):
    # A short-lived WebView utility can exit between enumeration and
    # QueryWorkingSet. Retry the complete process tree, never substitute 0.
    for attempt in range(3):
        try:
            return measure_tree(root)
        except psutil.AccessDenied as error:
            if attempt == 2:
                raise
            print("Retrying complete sample after access error for child",error.pid)
            time.sleep(.08)

def measure_tree(root):
    cpu={}
    rss=private=uss=0
    for p in [root,*root.children(recursive=True)]:
        try:
            with p.oneshot():
                t=p.cpu_times()
                m=p.memory_full_info()
                cpu[p.pid,p.create_time()]=t.user+t.system
                rss+=m.rss
                uss+=m.uss
                private+=m.private
        except psutil.NoSuchProcess:
            continue
    return time.perf_counter(),cpu,rss/MiB,uss/MiB,private/MiB

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("pid",type=int)
    parser.add_argument("output",type=Path)
    parser.add_argument("--duration",type=int,default=60)
    args=parser.parse_args()
    root=psutil.Process(args.pid)
    if root.name().lower()!="aether-desktop.exe" or args.duration<1:
        raise SystemExit("Expected the PID of a running aether-desktop.exe and positive duration")
    cores=psutil.cpu_count()
    rows=[]
    t0,prev,*_=sample(root)
    last=t0
    for i in range(1,args.duration+1):
        time.sleep(max(0,t0+i-time.perf_counter()))
        now,cpu,rss,uss,private=sample(root)
        delta=sum(max(0,t-prev.get(k,0)) for k,t in cpu.items())
        rows.append((round(now-t0,4),len(cpu),delta,round(delta*100/cores/(now-last),5),
                     round(uss,3),round(rss,3),round(private,3)))
        prev=cpu
        last=now
    header=["elapsed_s","processes","cpu_s","cpu_system_pct","uss_mib","rss_sum_mib","commit_private_mib"]
    with args.output.open("x",newline="",encoding="utf8") as f:
        writer=csv.writer(f)
        writer.writerow(header)
        writer.writerows(rows)
    print("logical processors",cores,"elapsed",rows[-1][0])
    print("time weighted CPU %",round(sum(row[2] for row in rows)*100/(last-t0)/cores,5))
    for i,col in enumerate(zip(*rows)):
        if i==1 or i>=3:
            print(header[i], "mean",round(stats.mean(col),4),"max",max(col))

if __name__=="__main__":
    main()
