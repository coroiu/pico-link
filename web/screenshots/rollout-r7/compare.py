# usage: python3 compare.py base after  -> computed-style diffs + masked pixel diffs per job
import sys,os,json
from PIL import Image, ImageChops, ImageDraw
base,after=sys.argv[1:3]; tol=12
tot_style=0; tot_px=0
for f in sorted(os.listdir(base)):
    if not f.endswith('.png'): continue
    n=f[:-4]
    sa=json.load(open(f'{base}/{n}.styles.json')); sb=json.load(open(f'{after}/{n}.styles.json'))
    msg=[]
    if len(sa)!=len(sb): msg.append(f'element count {len(sa)} vs {len(sb)}')
    else:
        d=[(a,b) for a,b in zip(sa,sb) if a!=b]
        if d: msg.append(f'{len(d)} elements differ, e.g. {d[0]}')
        tot_style+=len(d)
    a=Image.open(f'{base}/{f}').convert('RGB'); b=Image.open(f'{after}/{f}').convert('RGB')
    if a.size!=b.size: msg.append(f'SIZE {a.size} {b.size}')
    else:
        sc=a.size[0]/(390 if '390' in n else 1200)
        dd=ImageChops.difference(a,b).convert('L').point(lambda v:255 if v>tol else 0)
        dr=ImageDraw.Draw(dd)
        for x,y,w,h in json.load(open(f'{base}/{n}.mask.json'))+json.load(open(f'{after}/{n}.mask.json')):
            dr.rectangle([(x-2)*sc,(y-2)*sc,(x+w+2)*sc,(y+h+2)*sc],fill=0)
        c=sum(1 for v in dd.getdata() if v); tot_px+=c
        if c: msg.append(f'{c} px outside mask, bbox {dd.getbbox()}')
    print(n,'OK' if not msg else ' | '.join(msg))
print('TOTAL style diffs',tot_style,'px diffs',tot_px)
