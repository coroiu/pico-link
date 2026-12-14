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
def home(h,banner=None,fx_top=128,track=None,faults=(),fault_base=None,W=240,thumb=False,artist_y=116,bar_y=131):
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
        d.text((24,A+artist_y),trunc(d,artist,F_LBL,TR-24),font=F_LBL,fill=TS)
        d.line([24,A+bar_y,TR,A+bar_y],fill=DIV); d.line([24,A+bar_y+1,TR,A+bar_y+1],fill=DIV)
        e=24+int((TR-24)*prog); d.line([24,A+bar_y,e,A+bar_y],fill=TS); d.line([24,A+bar_y+1,e,A+bar_y+1],fill=TS)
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
# Round 3: neutral banner wording (the firmware string hero.rs:999 is a separate bead).
BANNER_MUTED="MUTED  Unmute on host"
T=("Everything In Its Right Place","Radiohead","play",0.38)
T2=("Bohemian Rhapsody - Remastered 2011","Queen","pause",0.71)
F4=[("AIR CONGESTED","x12",WARN),("USB UNDERRUN","x3",ERR),("ENC RESYNC","x2",WARN),("AIR LINK LOST","",ERR)]
save(home(240,track=T,fx_top=140),"np2-home-track-240")
save(home(240,track=T,fx_top=140,faults=F4),"np2-home-track-faults-240")
save(home(240,banner=BANNER_MUTED,fx_top=140,faults=F4[:2]),"np2-home-track-banner-240")
save(home(240,track=T2,fx_top=140),"np2-home-track-paused-240")
save(home(240,track=T,fx_top=140,faults=F4,W=320,thumb=True),"np2-home-track-faults-320x240")
save(home(240,banner=BANNER_MUTED,fx_top=140,faults=F4[:2],W=320,thumb=True),"np2-home-track-banner-320x240")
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

# ---------------------------------------------------------------- round 3
# Home: no thumbnail on either face; spacing scheme R3 (doc 1.2): artist 116,
# bar 130..131, FX 144 while a track is present. Fullscreen style B "cover".
import numpy as np
from PIL import ImageFilter
R3=dict(fx_top=144,artist_y=116,bar_y=130)
def keep(a,num,den):
    # RGB565-faithful darkening toward black: quantise to 565, scale, expand.
    a=np.asarray(a).astype(np.int32)
    q=np.stack([a[...,0]*31//255,a[...,1]*63//255,a[...,2]*31//255],-1)
    q=q*num//den
    return np.stack([q[...,0]*255//31,q[...,1]*255//63,q[...,2]*255//31],-1).astype(np.uint8)
def art_light(im,x,y,s):
    # Worst case for legibility: pale cover with a bright bottom third.
    d=ImageDraw.Draw(im)
    for i in range(s):
        t=i/s; d.line([x,y+i,x+s-1,y+i],fill=(int(235-20*t),int(225+20*t),int(200+40*t)))
    d.rectangle([x+int(s*.15),y+int(s*.15),x+int(s*.85),y+int(s*.55)],fill=(200,70,60))
    d.rectangle([x,y+int(s*.70),x+s-1,y+s-1],fill=(250,248,235))
    d.text((x+int(s*.1),y+int(s*.74)),"PALE COVER",font=f(int(s*.11),True),fill=(40,40,40))
def cover_bg(W,src="art"):
    """The image the helper sends for style B: W x 240, opaque, no device resampling.
    240 face: the square art. 320 face: square art centred, sides filled with a
    blurred, darkened stretch of the art (composed on the host)."""
    sq=Image.new("RGB",(240,240),BG)
    if src=="art": art(sq,0,0,240)
    elif src=="light": art_light(sq,0,0,240)
    if W==240: return sq
    fill=sq.resize((320,320)).crop((0,40,320,280)).filter(ImageFilter.GaussianBlur(14))
    fill=Image.fromarray(keep(fill,1,2)); fill.paste(sq,(40,0)); return fill
BAND=156   # overlay band top; soft edge 3 rows keep 1/2 + 3 rows keep 1/4, then keep 1/8 (doc 2.6)
def cover(W=240,src="art",state="play",title=T[0],artist=T[1],prog=0.38,muted=False):
    if src in("art","light"):
        base=cover_bg(W,src)
        if state=="pause": base=Image.fromarray(keep(base,1,2))   # whole frame dims while paused
        a=np.asarray(base).copy()
    else:
        # loading, or the helper said "no art for this track": same layout,
        # SURFACE field with a dim note glyph centred above the band.
        base=Image.new("RGB",(W,240),SURF); tile(base,W//2-40,BAND//2-40,80)
        ImageDraw.Draw(base).rectangle([W//2-40,BAND//2-40,W//2+39,BAND//2+39],outline=SURF)
        a=np.asarray(base).copy()
    src_px=np.asarray(cover_bg(W,src)) if src in("art","light") else np.asarray(base)
    a[BAND:BAND+3]=keep(src_px[BAND:BAND+3],1,2)
    a[BAND+3:BAND+6]=keep(src_px[BAND+3:BAND+6],1,4)
    a[BAND+6:]=keep(src_px[BAND+6:],1,8)
    im=Image.fromarray(a); d=ImageDraw.Draw(im); d.fontmode="1"
    col=TP if state=="play" else TS
    d.text((12,168),trunc(d,title,F_NAME,W-24),font=F_NAME,fill=col)
    d.text((12,188),trunc(d,artist,F_R10,W-24),font=F_R10,fill=TS)
    by=211
    if muted: d.text((12,by-4),"MUTED",font=F_LBL,fill=WARN); bx=52
    else: glyph(d,12,by-3,col,state); bx=26
    R=W-12
    d.rectangle([bx,by,R,by+1],fill=DIV); d.rectangle([bx,by,bx+int((R-bx)*prog),by+1],fill=TP if state=="play" else TS)
    d.text((bx,by+6),"1:23",font=F_R8,fill=TS); d.text((R-tw(d,"-2:52",F_R8),by+6),"-2:52",font=F_R8,fill=TS)
    return im
def spacing_sheet():
    """Before/after rhythm audit on the 240 face, annotated with line-box gaps."""
    Z=3; L=home(240,track=T,fx_top=140,faults=F4); Rt=home(240,track=T,faults=F4,**R3)
    L=L.resize((720,720),Image.NEAREST); Rt=Rt.resize((720,720),Image.NEAREST)
    sheet=Image.new("RGB",(720*2+300*2,760),(20,20,20)); d=ImageDraw.Draw(sheet); fn=f(22,True)
    def ann(x0,rows):
        for y0,y1,lab,c in rows:
            ya,yb=(16+y0)*Z+30,(16+y1)*Z+30
            d.rectangle([x0,ya,x0+8,yb-1],fill=c); d.text((x0+14,(ya+yb)//2-11),lab,font=fn,fill=c)
    sheet.paste(L,(0,30)); sheet.paste(Rt,(1020,30))
    d.text((10,2),"round 2 (FX 140)",font=fn,fill=TP); d.text((1030,2),"round 3 (FX 144)",font=fn,fill=TP)
    G=(120,220,120); Y=(240,200,60); RD=(240,110,90)
    # labels: estimated INK gap (line-box gap in brackets); doc section 1.2
    ann(730,[(88,100,"12 (8) bitrate>title",G),(110,116,"6 (3) title>artist",G),(124,131,"7 (5) artist>bar",RD),(133,140,"7 (7) bar>FX",RD),(148,158,"10 (8) FX>rule",Y),(158,165,"6 rule>fault",G)])
    ann(1750,[(88,100,"12 (8) bitrate>title",G),(110,116,"6 (3) title>artist",G),(124,130,"6 (4) artist>bar",G),(132,144,"12 (12) bar>FX",G),(152,158,"6 (4) FX>rule",G),(158,165,"6 rule>fault",G)])
    return sheet
save(home(240,track=T,**R3),"np3-home-track-240")
save(home(240,track=T2,**R3),"np3-home-track-paused-240")
save(home(240,track=T,faults=F4,**R3),"np3-home-track-faults-240")
save(home(240,banner=BANNER_MUTED,faults=F4[:2],**R3),"np3-home-track-banner-240")
save(home(240,track=T,W=320,**R3),"np3-home-track-320x240")
save(home(240,track=T,faults=F4,W=320,**R3),"np3-home-track-faults-320x240")
save(home(240,banner=BANNER_MUTED,faults=F4[:2],W=320,**R3),"np3-home-track-banner-320x240")
spacing_sheet().save(f"{OUT}/np3-home-spacing-audit.png")
for W,suf in((240,"240"),(320,"320x240")):
    save(cover(W),f"np3-cover-art-{suf}")
    save(cover(W,state="pause",title=T2[0],artist="Queen",prog=0.71),f"np3-cover-art-paused-{suf}")
    save(cover(W,src="light"),f"np3-cover-art-light-{suf}")
    save(cover(W,src="none"),f"np3-cover-noart-{suf}")
    save(cover(W,src="none",state="pause",title=T2[0],artist="Queen",prog=0.71),f"np3-cover-noart-paused-{suf}")
save(cover(240,muted=True),"np3-cover-art-muted-240")
NP3=[("HOME BLOCK","On",""),("IDLE VIEW","30 sec",""),("VIEW STYLE","Cover",""),("VIEW BRIGHT","25%",""),("ALBUM ART","On",""),("HELPER","Mac","ro"),("LAST SEEN","now","ro")]
save(settings(240,NP3,title="Now playing",focus=2),"np3-settings-np-240"); save(settings(240,NP3,title="Now playing",focus=2,W=320),"np3-settings-np-320x240")
