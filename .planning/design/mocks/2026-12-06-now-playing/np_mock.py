import sys
from PIL import Image, ImageDraw, ImageFont
OUT = sys.argv[1]
def c565(r,g,b): return (round(r*255/31), round(g*255/63), round(b*255/31))
BG=c565(1,2,2); SURF=c565(3,6,4); ELEV=c565(5,10,7); DIV=c565(6,12,8)
BRB=c565(18,34,31); TP=c565(30,61,30); TS=c565(20,40,23)
WARN=c565(31,44,4); ERR=c565(31,22,11)
H="/System/Library/Fonts/Helvetica.ttc"
def f(sz,bold): return ImageFont.truetype(H, sz, index=1 if bold else 0)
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
        else:
            lines.append(cur); cur=wd
    lines.append(cur)
    if len(lines)>maxl:
        lines=lines[:maxl]; lines[-1]=trunc(d,lines[-1]+" ~~~~~~~~",fn,w)
    return lines

def play(d,x,y,col,paused=False,hollow=False):
    if paused:
        d.rectangle([x,y,x+2,y+8],fill=col); d.rectangle([x+5,y,x+7,y+8],fill=col)
    else:
        pts=[(x,y),(x,y+8),(x+7,y+4)]
        d.polygon(pts,outline=col,fill=None if hollow else col)

def base(h, title="Pico Link", vol="23%", faults=0, title_glyph=None, title_col=TP, tb_progress=None):
    im=Image.new("RGB",(240,h),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    d.rectangle([0,0,239,15],fill=ELEV)
    x=12
    if title_glyph:
        play(d,12,4,title_col,paused=(title_glyph=="pause")); x=24
    vw=tw(d,vol,F_TITLE)
    d.text((x,1),trunc(d,title,F_TITLE,240-12-vw-20-x),font=F_TITLE,fill=title_col)
    d.text((240-22-vw,1),vol,font=F_TITLE,fill=TP)
    d.text((228,2),"*",font=F_LBL,fill=BRB)
    d.line([0,15,239,15],fill=DIV)
    if tb_progress is not None:
        d.line([0,15,int(239*tb_progress),15],fill=TS)
    # rail
    d.line([206,16,206,h],fill=DIV)
    slot=(h-16)//4
    for i,(k,lab) in enumerate([("A","devs"),("B",""),("X","why?"),("Y","link")]):
        y0=16+i*slot
        if i: d.line([206,y0,239,y0],fill=DIV)
        col=TP if lab else DIV
        d.text((223-tw(d,k,F_LBL)/2,y0+slot//2-14),k,font=F_LBL,fill=col)
        if lab: d.text((223-tw(d,lab,F_R8)/2,y0+slot//2),lab,font=F_R8,fill=TS)
    # hero body (abs y = 16 + rel)
    d.text((12,16+12),"WH-1000XM3",font=F_NAME,fill=TP)
    d.text((170,16+12),"OUT",font=F_LBL,fill=TS)
    d.text((12,16+40-6),"LDAC",font=F_HERO,fill=TP)
    d.text((12,16+76),"990 kbps",font=F_VAL,fill=TP)
    d.text((12+tw(d,"990 kbps ",F_VAL),16+80),"AUTO",font=F_LBL,fill=TS)
    d.text((12,16+128),"FX XM3",font=F_LBL,fill=TS)
    # meter 48 segs, 2px+1 gap, 143px tall, bottom at rel 214
    bot=16+214
    for ci,(x0,lv) in enumerate([(170,34),(186,31)]):
        for s in range(48):
            y=bot-(s*3)-2
            if s<lv: col = TP if s<30 else (WARN if s<42 else ERR)
            else: col=SURF
            d.rectangle([x0,y,x0+11,y+1],fill=col)
        hy=bot-(lv+3)*3-2; d.rectangle([x0,hy,x0+11,hy+1],fill=BRB)
    return im,d

def faults_rows(d,divider_rel,rows_rel,items):
    d.line([12,16+divider_rel,146,16+divider_rel],fill=DIV)
    for r,(txt,cnt,col) in zip(rows_rel,items):
        y=16+r
        d.rectangle([12,y+3,16,y+7],fill=col)
        d.text((24,y),txt,font=F_LBL,fill=col)
        if cnt: d.text((145-tw(d,cnt,F_LBL),y),cnt,font=F_LBL,fill=col)

TITLE="Bohemian Rhapsody - Remastered 2011"; ARTIST="Queen"
TITLE2="Everything In Its Right Place"; ARTIST2="Radiohead"

def np_block_240(d,title,artist,state="play",prog=0.38):
    x=24; w=146-x
    col = TP if state=="play" else TS
    play(d,12,16+148,col,paused=(state=="pause"),hollow=(state=="elsewhere"))
    d.text((x,16+145),trunc(d,title,F_B10,w),font=F_B10,fill=col)
    d.text((x,16+160),trunc(d,artist,F_R10,w),font=F_R10,fill=TS)
    if prog is not None:
        d.line([x,16+178,146,16+178],fill=DIV); d.line([x,16+179,146,16+179],fill=DIV)
        e=x+int(w*prog); d.line([x,16+178,e,16+178],fill=TS); d.line([x,16+179,e,16+179],fill=TS)

def np_band_320(d,title,artist,state="play",prog=0.38,el="1:23",rem="-2:22"):
    x=24; w=194-x; top=16+226
    d.line([12,top,194,top],fill=DIV)
    col = TP if state=="play" else TS
    play(d,12,top+9,col,paused=(state=="pause"))
    lines=wrap(d,title,F_B10,w,2)
    y=top+6
    for ln in lines:
        d.text((x,y),ln,font=F_B10,fill=col); y+=15
    d.text((x,y+2),trunc(d,artist,F_R10,w),font=F_R10,fill=TS)
    by=top+60
    d.rectangle([x,by,194,by+2],fill=DIV); d.rectangle([x,by,x+int(w*prog),by+2],fill=TS)
    d.text((x,by+5),el,font=F_R8,fill=TS); d.text((194-tw(d,rem,F_R8),by+5),rem,font=F_R8,fill=TS)

def save(im,name):
    im.resize((im.width*3,im.height*3),Image.NEAREST).save(f"{OUT}/{name}.png")

# Baseline (no helper): unchanged
im,d=base(240); save(im,"np-0-absent-240")
# Option A: title bar
im,d=base(240,title=TITLE,title_glyph="play",tb_progress=0.38); save(im,"np-A-titlebar-240")
im,d=base(240,title=TITLE,title_glyph="pause",title_col=TS,tb_progress=0.38); save(im,"np-A-titlebar-paused-240")
im,d=base(320,title=TITLE2,title_glyph="play",tb_progress=0.38)
faults_rows(d,158,[200],[("AIR CONGESTED","x99+",WARN)]); save(im,"np-A-titlebar-320")
# Option B: track block
im,d=base(240); np_block_240(d,TITLE2,ARTIST2); save(im,"np-B-block-240")
im,d=base(240); np_block_240(d,TITLE,ARTIST,state="pause"); save(im,"np-B-block-paused-240")
im,d=base(240); np_block_240(d,TITLE2,ARTIST2)
faults_rows(d,182,[200,188],[("AIR CONGESTED","x99+",WARN),("+2 more","",TS)]); save(im,"np-B-block-faults-240")
im,d=base(320); np_band_320(d,TITLE,ARTIST)
faults_rows(d,158,[200,188],[("AIR CONGESTED","x99+",WARN),("USB UNDERRUN","x3",ERR)]); save(im,"np-B-band-320")
# Option C: caption on Home + own screen
im,d=base(240)
play(d,12,16+148,TP); d.text((24,16+145),trunc(d,TITLE2+" - "+ARTIST2,F_LBL,122),font=F_LBL,fill=TS)
save(im,"np-C-caption-240")
im=Image.new("RGB",(240,240),BG); d=ImageDraw.Draw(im); d.fontmode="1"
d.rectangle([0,0,239,15],fill=ELEV); d.text((12,1),"Now playing",font=F_TITLE,fill=TP); d.text((240-22-tw(d,"23%",F_TITLE),1),"23%",font=F_TITLE,fill=TP)
d.line([206,16,206,240],fill=DIV)
for i,(k,lab) in enumerate([("A",""),("B","back"),("X",""),("Y","")]):
    y0=16+i*56
    if i: d.line([206,y0,239,y0],fill=DIV)
    d.text((223-tw(d,k,F_LBL)/2,y0+14),k,font=F_LBL,fill=TP if lab else DIV)
    if lab: d.text((223-tw(d,lab,F_R8)/2,y0+28),lab,font=F_R8,fill=TS)
y=16+14
for ln in wrap(d,TITLE,F_NAME,182,3):
    d.text((12,y),ln,font=F_NAME,fill=TP); y+=20
d.text((12,y+6),ARTIST,font=F_R10,fill=TS)
d.rectangle([12,16+160,194,16+162],fill=DIV); d.rectangle([12,16+160,12+int(182*.38),16+162],fill=TS)
d.text((12,16+167),"1:23",font=F_R8,fill=TS); d.text((194-tw(d,"-2:22",F_R8),16+167),"-2:22",font=F_R8,fill=TS)
play(d,12,16+194,TP); d.text((24,16+191),"LDAC 990 kbps",font=F_LBL,fill=TS)
save(im,"np-C-screen-240")
