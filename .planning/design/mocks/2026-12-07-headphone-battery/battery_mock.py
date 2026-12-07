# Mock generator for .planning/design/2026-12-07-headphone-battery-ux.md
# Usage: python3 -I battery_mock.py <outdir>
# TTF Helvetica stands in for u8g2 helvB10/helvB08: widths are within a few px.
import sys
from PIL import Image, ImageDraw, ImageFont
OUT=sys.argv[1]
def c565(r,g,b): return (round(r*255/31), round(g*255/63), round(b*255/31))
BG=c565(1,2,2); SURF=c565(3,6,4); DIV=c565(6,12,8)
BRB=c565(18,34,31); TP=c565(30,61,30); TS=c565(20,40,23)
WARN=c565(31,44,4); ERR=c565(31,22,11); OK=c565(8,54,17)
H="/System/Library/Fonts/Helvetica.ttc"
def f(sz,b): return ImageFont.truetype(H,sz,index=1 if b else 0)
F_TITLE=f(13,True); F_NAME=f(16,True); F_HERO=f(33,True); F_VAL=f(16,False); F_LBL=f(10,True); F_R8=f(10,False)
def tw(d,t,fn): return d.textlength(t,font=fn)

def tier(pct,charging):
    if charging: return "charging"
    if pct<=10: return "critical"
    if pct<=20: return "low"
    return "normal"
COL={"normal":TS,"low":WARN,"critical":ERR,"charging":OK}

def battery(d,right,mid,pct,charging=False):
    """Glyph-only battery, 15x8, right edge at `right`. Returns its left x."""
    t=tier(pct,charging)
    outline=TS if t=="charging" else COL[t]
    x0=right-15
    d.rectangle([x0,mid-4,x0+13,mid+3],outline=outline)          # body 14x8, 1px outline
    d.rectangle([x0+14,mid-2,x0+14,mid+1],fill=outline)          # nub 1x4
    px=min(10,-(-pct//10)) if pct>0 else 0                       # ceil(pct/10): 0..10 px
    if px: d.rectangle([x0+2,mid-2,x0+1+px,mid+1],fill=COL[t])   # inner well 10x4, 1px air
    return x0

def titlebar(d,W=240,vol="23%",volwarn=False,bat=None,charging=False,number=False,title="Pico Link"):
    d.rectangle([0,0,W-1,15],fill=SURF)
    mid=8; rc=W-12
    d.text((rc-8,2),"*",font=F_LBL,fill=BRB); rc-=8+6                   # BT glyph stand-in (8px)
    if vol:
        d.text((rc-tw(d,vol,F_TITLE),1),vol,font=F_TITLE,fill=WARN if volwarn else TP); rc-=int(tw(d,vol,F_TITLE))+10
    if bat is not None:
        x0=battery(d,rc,mid,bat,charging)
        if number:
            s=str(bat)
            d.text((x0-3-tw(d,s,F_LBL),3),s,font=F_LBL,fill=COL[tier(bat,charging)]); x0-=3+int(tw(d,s,F_LBL))
        rc=x0-6
    d.text((12,1),title,font=F_TITLE,fill=TP)
    d.line([0,15,W-1,15],fill=DIV)
    return rc  # title clip right edge

def rail(d,h,labels,W):
    R=W-34; d.line([R,16,R,h],fill=DIV); slot=(h-16)//4
    for i,(k,lab) in enumerate(zip("ABXY",labels)):
        y0=16+i*slot
        if i: d.line([R,y0,W-1,y0],fill=DIV)
        d.text((R+17-tw(d,k,F_LBL)/2,y0+slot//2-14),k,font=F_LBL,fill=TP if lab else DIV)
        if lab: d.text((R+17-tw(d,lab,F_R8)/2,y0+slot//2),lab,font=F_R8,fill=TS)
def meter(d,h,W):
    top=56; bot=h-10; n=32; pitch=(bot-top)//n
    for x0,lv in [(W-70,22),(W-54,20)]:
        for s in range(n):
            y=bot-(s+1)*pitch+1
            col=(TP if s<20 else (WARN if s<28 else ERR)) if s<lv else SURF
            d.rectangle([x0,y,x0+11,y+pitch-2],fill=col)
    d.text((W-70,28),"OUT",font=F_LBL,fill=TS)

def home(W=240,**tb):
    h=240; im=Image.new("RGB",(W,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    clip=titlebar(d,W=W,**tb); rail(d,h,["devs","","why?","link"],W); meter(d,h,W)
    d.text((12,28),"WH-1000XM4",font=F_NAME,fill=TP)
    d.text((12,50),"LDAC",font=F_HERO,fill=TP)
    d.text((12,92),"990 kbps",font=F_VAL,fill=TP)
    d.text((12+tw(d,"990 kbps ",F_VAL),96),"AUTO",font=F_LBL,fill=TS)
    d.text((12,144),"FX XM4",font=F_LBL,fill=TS)
    return im,clip

def save(im,name,z=3): im.resize((im.width*z,im.height*z),Image.NEAREST).save(f"{OUT}/{name}.png")

for W,suf in [(240,"240"),(320,"320x240")]:
    save(home(W)[0],f"bat-0-absent-{suf}")
    save(home(W,bat=80)[0],f"bat-A-normal-{suf}")
    save(home(W,bat=15)[0],f"bat-A-low-{suf}")
save(home(240,bat=80,number=True)[0],"bat-B-number-240")

rows=[("absent / unsupported / pending",dict()),("100%",dict(bat=100)),("80%",dict(bat=80)),("45%",dict(bat=45)),
      ("21% (last normal)",dict(bat=21)),("20% low: amber",dict(bat=20)),("10% critical: red",dict(bat=10)),("3% critical",dict(bat=3)),
      ("charging 60%",dict(bat=60,charging=True)),("MUTE + low",dict(bat=15,vol="MUTE",volwarn=True)),("vol 100% + bat 100%",dict(bat=100,vol="100%")),
      ("Plan B number, 80",dict(bat=80,number=True)),("Plan B number, 15",dict(bat=15,number=True))]
Z=4; W=240; LW=230
sheet=Image.new("RGB",(W*Z+LW,len(rows)*18*Z),(24,24,28)); sd=ImageDraw.Draw(sheet); lf=f(18,False)
for i,(lab,kw) in enumerate(rows):
    strip=Image.new("RGB",(W,16),BG); d=ImageDraw.Draw(strip); d.fontmode="1"
    clip=titlebar(d,W=W,**kw)
    sheet.paste(strip.resize((W*Z,16*Z),Image.NEAREST),(LW,i*18*Z))
    sd.text((8,i*18*Z+14),lab,font=lf,fill=(220,220,220))
    sd.text((8,i*18*Z+38),f"title clip {clip-12}px",font=f(14,False),fill=(150,150,150))
sheet.save(f"{OUT}/bat-titlebar-states-240.png")

WBG=(0x14,0x13,0x1c); FG=(0xee,0xec,0xf8); MUT=(0xa5,0xa2,0xbd); ACC=(0x94,0x8a,0xff); SUC=(0x42,0xdb,0x8c); WWARN=(0xff,0xb2,0x21); WERR=(0xff,0x59,0x5a)
def webbat(d,x,y,w,h,pct,col,charging=False):
    d.rounded_rectangle([x,y,x+w,y+h],radius=3,outline=col,width=3)
    d.rectangle([x+w+2,y+h//2-4,x+w+5,y+h//2+4],fill=col)
    inner=w-12; px=int(round(inner*pct/100)) if pct>0 else 0
    if px: d.rectangle([x+6,y+6,x+6+max(3,px),y+h-6],fill=SUC if charging else col)
def webrow(width,compact,pct=None,charging=False,label=""):
    s=2; im=Image.new("RGB",(width*s,52*s),WBG); d=ImageDraw.Draw(im)
    fb=f((15 if compact else 17)*s,True); ft=f((13 if compact else 15)*s,True); fn=f((13 if compact else 15)*s,True)
    x=(12 if compact else 20)*s; d.text((x,16*s),"Pico Link",font=fb,fill=FG)
    x+=int(tw(d,"Pico Link",fb))+(10 if compact else 20)*s
    for t in ["Home","Effects"]:
        d.text((x,17*s),t,font=fn,fill=MUT); x+=int(tw(d,t,fn))+(16 if compact else 28)*s
    gap=(8 if compact else 14)*s; r=width*s-(12 if compact else 20)*s
    d.ellipse([r-10*s,21*s,r,31*s],fill=SUC); r-=10*s+gap
    bw=(11 if compact else 14)*s
    d.line([(r-bw+3*s,20*s),(r-3*s,30*s),(r-bw//2,34*s),(r-bw//2,16*s),(r-3*s,22*s),(r-bw+3*s,32*s)],fill=ACC,width=2*s); r-=bw+gap
    v="23%"; d.text((r-tw(d,v,ft),16*s),v,font=ft,fill=FG); r-=int(tw(d,v,ft))+gap+4*s
    if pct is not None:
        col=WERR if pct<=10 else (WWARN if pct<=20 else MUT)
        if charging: col=MUT
        w,h=(18*s,10*s) if compact else (22*s,12*s)
        webbat(d,r-w-4*s,26*s-h//2,w,h,pct,col,charging)
    d.line([0,52*s-1,width*s,52*s-1],fill=(0x2a,0x28,0x38),width=s)
    d.text((6,2),label,font=f(18,False),fill=(120,120,130))
    return im
ims=[webrow(900,False,None,label="wide, absent"),webrow(900,False,80,label="wide, 80%  (title/aria: Headphones battery 80%. Left 80, Right 85, Case 40. Updated 4 min ago)"),
     webrow(900,False,15,label="wide, 15% low"),webrow(900,False,60,True,label="wide, charging"),
     webrow(390,True,None,label="compact 390, absent"),webrow(390,True,80,label="compact 390, 80%"),webrow(390,True,8,label="compact 390, 8% critical")]
tot=Image.new("RGB",(1800,sum(i.height+8 for i in ims)),(40,40,48)); y=0
for i in ims: tot.paste(i,(0,y)); y+=i.height+8
tot.save(f"{OUT}/bat-web-topbar.png")
