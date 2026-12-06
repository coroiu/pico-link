import sys
from PIL import Image, ImageDraw, ImageFont
OUT=sys.argv[1]
def c565(r,g,b): return (round(r*255/31), round(g*255/63), round(b*255/31))
BG=c565(1,2,2); SURF=c565(3,6,4); ELEV=c565(5,10,7); DIV=c565(6,12,8)
BRAND=c565(11,18,26); BRB=c565(18,34,31); TP=c565(30,61,30); TS=c565(20,40,23)
WARN=c565(31,44,4); ERR=c565(31,22,11)
H="/System/Library/Fonts/Helvetica.ttc"
def f(sz,b): return ImageFont.truetype(H,sz,index=1 if b else 0)
F_TITLE=f(13,True); F_NAME=f(16,True); F_HERO=f(33,True); F_VAL=f(16,False)
F_LBL=f(10,True); F_R8=f(10,False); F_B10=f(13,True); F_R10=f(13,False)
def tw(d,t,fn): return d.textlength(t,font=fn)
def trunc(d,t,fn,w):
    if tw(d,t,fn)<=w: return t
    while t and tw(d,t+"...",fn)>w: t=t[:-1]
    return t.rstrip()+"..."
def wrap(d,t,fn,w,maxl):
    words=t.split(); lines=[]; cur=""
    for wd in words:
        nxt=(cur+" "+wd).strip()
        if tw(d,nxt,fn)<=w: cur=nxt
        else: lines.append(cur); cur=wd
    lines.append(cur)
    if len(lines)>maxl:
        rest=" ".join(lines[maxl-1:]); lines=lines[:maxl-1]+[trunc(d,rest,fn,w)]
    return lines
def glyph(d,x,y,col,state="play"):
    if state=="pause":
        d.rectangle([x,y,x+2,y+8],fill=col); d.rectangle([x+5,y,x+7,y+8],fill=col)
    else: d.polygon([(x,y),(x,y+8),(x+7,y+4)],fill=col)
def titlebar(d,title="Pico Link",vol="23%",W=240):
    d.rectangle([0,0,W-1,15],fill=ELEV)
    d.text((12,1),title,font=F_TITLE,fill=TP)
    if vol: d.text((W-22-tw(d,vol,F_TITLE),1),vol,font=F_TITLE,fill=TP); d.text((W-12,2),"*",font=F_LBL,fill=BRB)
    d.line([0,15,W-1,15],fill=DIV)
def rail(d,h,labels,W=240):
    R=W-34; d.line([R,16,R,h],fill=DIV); slot=(h-16)//4
    for i,(k,lab) in enumerate(zip("ABXY",labels)):
        y0=16+i*slot
        if i: d.line([R,y0,W-1,y0],fill=DIV)
        d.text((R+17-tw(d,k,F_LBL)/2,y0+slot//2-14),k,font=F_LBL,fill=TP if lab else DIV)
        if lab: d.text((R+17-tw(d,lab,F_R8)/2,y0+slot//2),lab,font=F_R8,fill=TS)
def meter(d,h,W=240):
    top=16+40; bot=16+(h-16)-10; n=32; pitch=(bot-top)//n
    for x0,lv in [(W-70,22),(W-54,20)]:
        for s in range(n):
            y=bot-(s+1)*pitch+1
            col=(TP if s<20 else (WARN if s<28 else ERR)) if s<lv else SURF
            d.rectangle([x0,y,x0+11,y+pitch-2],fill=col)
        hy=bot-(lv+3)*pitch+1; d.rectangle([x0,hy,x0+11,hy+pitch-2],fill=BRB)
    d.text((W-70,16+12),"OUT",font=F_LBL,fill=TS)
def home(h,banner=None,fx_top=128,track=None,faults=(),fault_base=None,W=240,thumb=False):
    im=Image.new("RGB",(W,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    titlebar(d,W=W); rail(d,h,["devs","","why?","link"],W); meter(d,h,W)
    HB=W-82; TR=HB-12   # hero_body width, text right rule
    if thumb and (track or banner): art(im,TR-56,16+40,56)
    A=16
    d.text((12,A+12),"WH-1000XM3",font=F_NAME,fill=TP)
    d.text((12,A+40-6),"LDAC",font=F_HERO,fill=TP)
    d.text((12,A+76),"990 kbps",font=F_VAL,fill=TP)
    d.text((12+tw(d,"990 kbps ",F_VAL),A+80),"AUTO",font=F_LBL,fill=TS)
    if banner:
        d.rectangle([0,A+100,HB-1,A+119],fill=ELEV); d.text((12,A+104),banner,font=F_LBL,fill=WARN)
    elif track:
        title,artist,state,prog=track
        col=TP if state=="play" else TS
        glyph(d,12,A+102,col,state)
        d.text((24,A+99),trunc(d,title,F_B10,TR-24),font=F_B10,fill=col)
        d.text((24,A+116),trunc(d,artist,F_LBL,TR-24),font=F_LBL,fill=TS)
        d.line([24,A+131,TR,A+131],fill=DIV); d.line([24,A+132,TR,A+132],fill=DIV)
        e=24+int((TR-24)*prog); d.line([24,A+131,e,A+131],fill=TS); d.line([24,A+132,e,A+132],fill=TS)
    d.text((12,A+fx_top),"FX XM3",font=F_LBL,fill=TS)
    if faults:
        fb=fault_base if fault_base is not None else 0
        d.line([0,A+158+fb,HB-1,A+158+fb],fill=TS)
        for r,(txt,cnt,col) in zip([200,188,176,164],faults):
            y=A+r+fb; d.rectangle([12,y+3,16,y+7],fill=col)
            d.text((24,y+1),txt,font=F_LBL,fill=col)
            if cnt: d.text((TR-1-tw(d,cnt,F_LBL),y+1),cnt,font=F_LBL,fill=col)
    return im
def art(im,x,y,s):
    d=ImageDraw.Draw(im)
    for i in range(s):
        t=i/s; d.line([x,y+i,x+s-1,y+i],fill=(int(200-120*t),int(60+40*t),int(80+120*t)))
    d.ellipse([x+s*0.3,y+s*0.3,x+s*0.7,y+s*0.7],fill=(240,200,90))
    d.rectangle([x,y+int(s*0.78),x+s-1,y+s-1],fill=(30,30,50))
def tile(im,x,y,s):
    d=ImageDraw.Draw(im); d.rectangle([x,y,x+s-1,y+s-1],fill=SURF)
    cx,cy=x+s//2,y+s//2   # simple note glyph
    d.ellipse([cx-12,cy+4,cx-2,cy+12],fill=DIV); d.rectangle([cx-4,cy-16,cx-2,cy+8],fill=DIV)
    d.rectangle([cx-4,cy-16,cx+8,cy-13],fill=DIV)
def np_view(h,mode="art",state="play",title="Everything In Its Right Place",artist="Radiohead",prog=0.38,muted=False):
    im=Image.new("RGB",(240,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    tall=h>=320
    if mode in("art","loading"):
        s=240 if tall else 160; x=0 if tall else 40; y=0 if tall else 12
        (art if mode=="art" else tile)(im,x,y,s)
        ty=y+s+(10 if tall else 8)
        lines=wrap(d,title,F_NAME,216,1)
        for ln in lines:
            d.text((120-tw(d,ln,F_NAME)/2,ty),ln,font=F_NAME,fill=TP if state=="play" else TS); ty+=18
        d.text((120-tw(d,trunc(d,artist,F_R10,216),F_R10)/2,ty+1),trunc(d,artist,F_R10,216),font=F_R10,fill=TS)
        by=ty+(22 if tall else 21)
    else:
        ty=36 if tall else 28
        d.text((12,ty),"NOW PLAYING",font=F_LBL,fill=TS); ty+=20
        for ln in wrap(d,title,F_NAME,216,4 if tall else 3):
            d.text((12,ty),ln,font=F_NAME,fill=TP if state=="play" else TS); ty+=20
        d.text((12,ty+4),artist,font=F_R10,fill=TS)
        by=(h-48) if tall else 200
    col=TP if state=="play" else TS
    if muted:
        d.text((12,by-4),"MUTED",font=F_LBL,fill=WARN); bx=52
    else:
        glyph(d,12,by-3,col,state); bx=26
    d.rectangle([bx,by,228,by+1],fill=DIV); d.rectangle([bx,by,bx+int((228-bx)*prog),by+1],fill=TS)
    if tall or mode=="noart":
        d.text((bx,by+6),"1:23",font=F_R8,fill=TS); d.text((228-tw(d,"-2:52",F_R8),by+6),"-2:52",font=F_R8,fill=TS)
    return im
def settings(h,rows,title="Settings",focus=0,W=240):
    im=Image.new("RGB",(W,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    titlebar(d,title,None,W); rail(d,h,["open","back","",""],W); RR=W-46
    rh=24
    for i,(lab,val,note) in enumerate(rows):
        y=16+i*rh
        if y+rh>h: break
        if i==focus: d.rectangle([0,y,W-35,y+rh-1],fill=ELEV); d.rectangle([0,y,2,y+rh-1],fill=BRB)
        d.text((12,y+7),lab,font=F_LBL,fill=TP if note!="ro" else TS)
        if val:
            vc=TP if note!="ro" else TS
            vx=RR-tw(d,val,F_R10)-(0 if note=="ro" else 8)
            d.text((vx,y+5),val,font=F_R10,fill=vc)
            if note!="ro": d.text((RR-6,y+6),">",font=F_R10,fill=TS)
        d.line([12,y+rh-1,RR,y+rh-1],fill=DIV)
    return im
def save(im,name): im.resize((im.width*3,im.height*3),Image.NEAREST).save(f"{OUT}/{name}.png")

def np_land(mode="art",state="play",title="Everything In Its Right Place",artist="Radiohead",prog=0.38,muted=False):
    W,h=320,240
    im=Image.new("RGB",(W,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    col=TP if state=="play" else TS
    if mode in ("art","loading"):
        (art if mode=="art" else tile)(im,12,12,160)
        x=188; cw=W-12-x; ty=20
        for ln in wrap(d,title,F_NAME,cw,4): d.text((x,ty),ln,font=F_NAME,fill=col); ty+=19
        for ln in wrap(d,artist,F_R10,cw,2): d.text((x,ty+4),ln,font=F_R10,fill=TS); ty+=15
    else:
        ty=28; d.text((12,ty),"NOW PLAYING",font=F_LBL,fill=TS); ty+=20
        for ln in wrap(d,title,F_NAME,296,3): d.text((12,ty),ln,font=F_NAME,fill=col); ty+=20
        d.text((12,ty+4),artist,font=F_R10,fill=TS)
    by=200
    if muted: d.text((12,by-4),"MUTED",font=F_LBL,fill=WARN); bx=52
    else: glyph(d,12,by-3,col,state); bx=26
    d.rectangle([bx,by,W-12,by+1],fill=DIV); d.rectangle([bx,by,bx+int((W-12-bx)*prog),by+1],fill=TS)
    d.text((bx,by+6),"1:23",font=F_R8,fill=TS); d.text((W-12-tw(d,"-2:52",F_R8),by+6),"-2:52",font=F_R8,fill=TS)
    return im
T=("Everything In Its Right Place","Radiohead","play",0.38)
T2=("Bohemian Rhapsody - Remastered 2011","Queen","pause",0.71)
F4=[("AIR CONGESTED","x12",WARN),("USB UNDERRUN","x3",ERR),("ENC RESYNC","x2",WARN),("AIR LINK LOST","",ERR)]
save(home(240,track=T,fx_top=140),"np2-home-track-240")
save(home(240,track=T,fx_top=140,faults=F4),"np2-home-track-faults-240")
save(home(240,banner="MUTED  Unmute on Mac",fx_top=140,faults=F4[:2]),"np2-home-track-banner-240")
save(home(240,track=T2,fx_top=140),"np2-home-track-paused-240")
save(home(240,track=T,fx_top=140,faults=F4,W=320,thumb=True),"np2-home-track-faults-320x240")
save(home(240,banner="MUTED  Unmute on Mac",fx_top=140,faults=F4[:2],W=320,thumb=True),"np2-home-track-banner-320x240")
save(np_view(240),"np2-np-art-240"); save(np_land(),"np2-np-art-320x240")
save(np_view(240,mode="loading"),"np2-np-loading-240"); save(np_land(mode="loading"),"np2-np-loading-320x240")
save(np_view(240,state="pause",title=T2[0],artist="Queen",prog=0.71),"np2-np-art-paused-240")
save(np_land(state="pause",title=T2[0],artist="Queen",prog=0.71),"np2-np-art-paused-320x240")
save(np_view(240,mode="noart",title=T2[0],artist="Queen"),"np2-np-noart-240")
save(np_land(mode="noart",title=T2[0],artist="Queen"),"np2-np-noart-320x240")
save(np_view(240,muted=True),"np2-np-art-muted-240")
S=[("BUFFER","Low latency",""),("LDAC MIN","330 kbps",""),("IDLE SCREEN","Dim",""),("IDLE AFTER","1 min",""),("NOW PLAYING","Mac","")]
NP=[("HOME BLOCK","On",""),("IDLE VIEW","30 sec",""),("VIEW BRIGHT","25%",""),("ALBUM ART","On",""),("HELPER","Mac","ro"),("LAST SEEN","now","ro")]
save(settings(240,S,focus=4),"np2-settings-240"); save(settings(240,S,focus=4,W=320),"np2-settings-320x240")
save(settings(240,NP,title="Now playing",focus=1),"np2-settings-np-240"); save(settings(240,NP,title="Now playing",focus=1,W=320),"np2-settings-np-320x240")
