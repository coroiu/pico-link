import re,sys
t=open(sys.argv[1],errors='replace').read()
def last(pat,all_=False):
    m=re.findall(pat,t); return m
def firstlast(name,pat):
    m=re.findall(pat,t)
    return (int(m[0]),int(m[-1])) if m else None
for n,p in [("resync_drops",r"resync_drops=(\d+)"),("resync_events",r"resync_events=(\d+)"),("stop_queue_full",r"stop_queue_full=(\d+)"),
            ("starved_us",r"starved_us=(\d+)"),("flush_frames",r"flush_frames=(\d+)"),("stall_episodes",r"stall_episodes=(\d+)"),("max_grant_gap_us",r"max_grant_gap_us=(\d+)"),("pkt_fail",r"pkt_fail=(\d+)"),("und",r" und=(\d+)"),("ovr_frames",r"ovr_frames=(\d+)"),("fill_short_read",r"fill_short_read=(\d+)"),("abr_steps_down",r"abr_steps_down=(\d+)"),("rejected_inbound",r"rejected_inbound=(\d+)")]:
    m=[int(x) for x in re.findall(p,t)]
    if m: print(f"{n}: first={m[0]} last={m[-1]} max={max(m)} samples={len(m)}")
sp=[int(x) for x in re.findall(r"stall_gap_over_20ms=(\d+)",t)]
if sp: print("stall_gap_over_20ms first/last",sp[0],sp[-1])
ac=re.findall(r"acl_can_send=(\d)",t); print("acl_can_send=0 samples:",ac.count('0'),"of",len(ac))
bk=[int(x) for x in re.findall(r"blocked_ms=(\d+)",t)]
if bk: print("blocked_ms max",max(bk))
for k in ["boot","Pico Link boot","powering on HCI","WEDGE","wedge","reboot","panic","Hardware_Error","hardware error","DISCONNECTED","CONNECTED","LE conn update","ATT MTU","LE_Read_Buffer","adv ON","adv OFF"]:
    c=len(re.findall(re.escape(k),t)); 
    if c: print(f"'{k}': {c}")
print("codec:",set(re.findall(r"codec=(\w+) bitrate=(\d+)",t)),"live_kbps",set(re.findall(r"live_kbps=(\d+)",t)))
ss=[int(x) for x in re.findall(r"ble: st .*?notif_ok=(\d+)",t)]
if ss: print("notif_ok last",ss[-1])
m=re.findall(r"ble: st .*",t); 
if m: print(m[-1])
up=re.findall(r"tick_count=(\d+)",t)
if up: print("tick_count first/last",up[0],up[-1],"(reset if decreasing)", any(int(b)<int(a) for a,b in zip(up,up[1:])))
