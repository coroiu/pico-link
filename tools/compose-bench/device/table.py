import sys, statistics as st
sys.argv=[sys.argv[0]]
from parse import load
def row(path, key):
    d,_=load(path); out={}
    for k,v in d.items():
        name=k.split('(')[0]
        xs=sorted(x[key] for x in v)
        out[name]=(st.median(xs)/1000,xs[0]/1000,xs[-1]/1000,len(v))
    return out
import glob
for mode,keys in (("565",["r"]),("666",["r","c666","blit"])):
    for key in keys:
        print(f"-- {mode} {key}")
        for p in sorted(glob.glob(f"caps/{mode}-*.log")):
            r=row(p,key)
            print(f"{p[5:-4]:16s} "+"  ".join(f"{n}:{r[n][0]:5.2f}({r[n][1]:.2f}-{r[n][2]:.2f};{r[n][3]})" if n in r else f"{n}: -" for n in ["home","menu","settings","devices","home2"]) + ("  EXTRA "+str([k for k in r if k.startswith('run')]) if any(k.startswith('run') for k in r) else ""))
