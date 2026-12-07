# Mock generator for .planning/design/2026-12-07-hd-voice-ux.md
# Usage: python3 -I voice_mock.py <outdir>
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

def mic_chip(d,right,mid):
    """Filled red chip: mic glyph stand-in + MIC. Right edge at `right`. Returns left x."""
    w=30; x0=right-w
    d.rounded_rectangle([x0,mid-6,right,mid+5],radius=3,fill=ERR)
    # glyph stand-in: capsule + stem (real build: open_iconic_all 1x 'microphone')
    d.rounded_rectangle([x0+4,mid-4,x0+7,mid+1],radius=1,fill=BG); d.line([x0+5,mid+2,x0+5,mid+3],fill=BG)
    d.text((x0+10,mid-6),"MIC",font=F_LBL,fill=BG)
    return x0

def titlebar(d,W,mic=False,vol="23%",title="Pico Link"):
    d.rectangle([0,0,W-1,15],fill=SURF); mid=8; rc=W-12
    d.text((rc-8,2),"*",font=F_LBL,fill=BRB); rc-=8+6
    d.text((rc-tw(d,vol,F_TITLE),1),vol,font=F_TITLE,fill=TP); rc-=int(tw(d,vol,F_TITLE))+10
    if mic: rc=mic_chip(d,rc,mid)-6
    d.text((12,1),title,font=F_TITLE,fill=TP); d.line([0,15,W-1,15],fill=DIV)

def rail(d,labels,W,h=240):
    R=W-34; d.line([R,16,R,h],fill=DIV); slot=(h-16)//4
    for i,(k,lab) in enumerate(zip("ABXY",labels)):
        y0=16+i*slot
        if i: d.line([R,y0,W-1,y0],fill=DIV)
        d.text((R+17-tw(d,k,F_LBL)/2,y0+slot//2-14),k,font=F_LBL,fill=TP if lab else DIV)
        if lab: d.text((R+17-tw(d,lab,F_R8)/2,y0+slot//2),lab,font=F_R8,fill=TS)

def meter(d,W,voice=False,h=240,lv=(22,20)):
    top=56; bot=h-10; n=32; pitch=(bot-top)//n
    for x0,l in [(W-70,lv[0]),(W-54,lv[1])]:
        for s in range(n):
            y=bot-(s+1)*pitch+1
            col=(TP if s<20 else (WARN if s<28 else ERR)) if s<l else SURF
            d.rectangle([x0,y,x0+11,y+pitch-2],fill=col)
    if voice:
        d.text((W-70,28),"OUT",font=F_LBL,fill=TS); d.text((W-55,40),"MIC",font=F_LBL,fill=ERR)
    else:
        d.text((W-70,28),"OUT",font=F_LBL,fill=TS)

def home(W=320,state="off"):
    im=Image.new("RGB",(W,240),BG); d=ImageDraw.Draw(im); d.fontmode="1"
    voice=state=="on"
    titlebar(d,W,mic=voice)
    b={"off":"voice","starting":"","on":"music","failed":"voice","stopping":"","nohfp":"","none":""}[state]
    x="why?" if state=="failed" else ""
    rail(d,["devs",b,x,"link"],W)
    if state=="none":
        d.text((12,28),"No headphones",font=F_NAME,fill=TS)
        d.text((12,52),"A: devices",font=F_VAL,fill=TS); return im
    meter(d,W,voice=voice,lv=(18,14) if voice else (22,20))
    d.text((12,28),"WH-1000XM4",font=F_NAME,fill=TP)
    if voice:
        d.text((12,50),"mSBC",font=F_HERO,fill=TP)
        d.text((12,92),"Voice 16 kHz",font=F_VAL,fill=TP)
        d.text((12,114),"music is mono, lower quality",font=F_R8,fill=TS)
    else:
        d.text((12,50),"LDAC",font=F_HERO,fill=TP if state!="starting" and state!="stopping" else TS)
        if state=="starting": d.text((12,92),"Starting mic...",font=F_VAL,fill=TS)
        elif state=="stopping": d.text((12,92),"Back to music...",font=F_VAL,fill=TS)
        else:
            d.text((12,92),"990 kbps",font=F_VAL,fill=TP); d.text((12+tw(d,"990 kbps ",F_VAL),96),"AUTO",font=F_LBL,fill=TS)
    if state=="failed":
        d.line([12,196,W-84,196],fill=DIV)
        d.text((12,202),"!",font=F_LBL,fill=WARN); d.text((22,202),"Mic didn't start",font=F_LBL,fill=WARN)
    return im

def save(im,name,z=3): im.resize((im.width*z,im.height*z),Image.NEAREST).save(f"{OUT}/{name}.png")
for s in ["off","starting","on","stopping","failed","nohfp","none"]:
    save(home(320,s),f"voice-{s}-320x240")

# Settings screen with the chip still visible (chip is global chrome)
im=Image.new("RGB",(320,240),BG); d=ImageDraw.Draw(im); d.fontmode="1"
titlebar(d,320,mic=True,title="Settings"); rail(d,["open","back","",""],320)
for i,t in enumerate(["Codec","Max bitrate","Buffer","Backup"]):
    d.text((12,28+i*28),t,font=F_VAL,fill=TP if i else TP)
save(im,"voice-on-settings-320x240")

# Web: top bar chip + Home device card toggle
WBG=(0x14,0x13,0x1c); CARD=(0x1d,0x1b,0x28); FG=(0xee,0xec,0xf8); MUT=(0xa5,0xa2,0xbd); ACC=(0x94,0x8a,0xff); WERR=(0xff,0x59,0x5a); WWARN=(0xff,0xb2,0x21)
def web(on,state_note=None,label=""):
    s=2; W=900; im=Image.new("RGB",(W*s,250*s),WBG); d=ImageDraw.Draw(im)
    fb=f(17*s,True); fn=f(15*s,True); ft=f(14*s,False); fs=f(12*s,False)
    d.text((20*s,16*s),"Pico Link",font=fb,fill=FG); d.text((130*s,17*s),"Home",font=fn,fill=FG); d.text((190*s,17*s),"Effects",font=fn,fill=MUT)
    r=(W-20)*s; d.ellipse([r-10*s,21*s,r,31*s],fill=(0x42,0xdb,0x8c)); r-=24*s
    d.text((r-14*s,16*s),"B",font=fn,fill=ACC); r-=28*s
    d.text((r-tw(d,"23%",fn),16*s),"23%",font=fn,fill=FG); r-=int(tw(d,"23%",fn))+18*s
    if on:
        w=58*s; d.rounded_rectangle([r-w,15*s,r,35*s],radius=10*s,fill=WERR); d.text((r-w+10*s,17*s),"• MIC",font=f(13*s,True),fill=WBG)
    d.line([0,52*s,W*s,52*s],fill=(0x2a,0x28,0x38),width=s)
    x0=20*s; y0=70*s; d.rounded_rectangle([x0,y0,(W-20)*s,235*s],radius=12*s,fill=CARD)
    d.text((x0+20*s,y0+16*s),"WH-1000XM4",font=fb,fill=FG)
    d.text((x0+20*s,y0+44*s),("mSBC  Voice 16 kHz" if on else "LDAC  990 kbps"),font=ft,fill=MUT)
    d.text((x0+20*s,y0+90*s),"Microphone (HD voice)",font=fn,fill=FG)
    note=state_note or ("Mic is live. Music plays in mono at lower quality." if on else "Turn on for calls. Music drops to mono, lower quality, while on.")
    d.text((x0+20*s,y0+114*s),note,font=fs,fill=WWARN if state_note and "didn't" in state_note else MUT)
    tx=(W-110)*s; ty=y0+92*s
    d.rounded_rectangle([tx,ty,tx+52*s,ty+28*s],radius=14*s,fill=WERR if on else (0x3a,0x38,0x48))
    k=tx+(28*s if on else 4*s); d.ellipse([k,ty+4*s,k+20*s,ty+24*s],fill=FG)
    d.text((6,2),label,font=f(18,False),fill=(120,120,130))
    return im
ims=[web(False,label="voice off"),web(True,label="voice on"),web(False,"Starting mic...",label="starting (switch disabled)"),web(False,"Mic didn't start. This headset may not support it.",label="failed")]
tot=Image.new("RGB",(1800,sum(i.height+8 for i in ims)),(40,40,48)); y=0
for i in ims: tot.paste(i,(0,y)); y+=i.height+8
tot.save(f"{OUT}/voice-web.png")
