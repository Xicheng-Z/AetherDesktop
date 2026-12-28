"""Create a fresh synthetic file-search fixture. No user documents are read."""
from pathlib import Path
import os
root=Path(os.environ["AETHER_BENCH_ROOT"])
root.mkdir()
for i in range(1000):
    d=root/str(i)
    d.mkdir()
    for x in range(40):
        name='报告摘要' if x%5==0 else 'Report'
        (d/f'{name}-{i}-{x}-2026.pdf').touch(exist_ok=False)
