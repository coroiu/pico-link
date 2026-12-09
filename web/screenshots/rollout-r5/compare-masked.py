import sys,os,json
from PIL import Image, ImageChops
tol=12
res={}
for f in sorted(os.listdir('base')):
    if not f.endswith('.png'): continue
    n=f[:-4]
    a=Image.open(f'base/{f}').convert('RGB'); b=Image.open(f'after/{f}').convert('RGB')
    if a.size!=b.size: res[n]=('SIZE',a.size,b.size); continue
    sc=a.size[0]/ (390 if '390' in n else 1200)
    d=ImageChops.difference(a,b).convert('L').point(lambda v:255 if v>tol else 0)
    from PIL import ImageDraw
    dr=ImageDraw.Draw(d)
    ms=json.load(open(f'base/{n}.mask.json'))+json.load(open(f'after/{n}.mask.json'))
    for x,y,w,h in ms:
        dr.rectangle([ (x-2)*sc,(y-2)*sc,(x+w+2)*sc,(y+h+2)*sc],fill=0)
    cnt=sum(1 for v in d.getdata() if v)
    res[n]=(cnt,d.getbbox() if cnt else None)
for n,v in res.items(): print(n,*v)
