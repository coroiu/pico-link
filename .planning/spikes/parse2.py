import re,sys
t=open(sys.argv[1],errors='replace').read()
mk=sys.argv[2] if len(sys.argv)>2 else "debug-remote: BLE STATUS"
i=t.rfind(mk); 
if i<0: i=t.rfind("debug-remote: BLE TRAFFIC")
if i<0: i=0
t=t[i:]
out={}
for n,p in [("resync_drops",r"resync_drops=(\d+)"),("resync_events",r"resync_events=(\d+)"),("stop_queue_full",r"stop_queue_full=(\d+)"),("stall_episodes",r"stall_episodes=(\d+)"),("max_grant_gap_us",r"max_grant_gap_us=(\d+)"),("gap>20ms",r"stall_gap_over_20ms=(\d+)"),("gap>50ms",r"stall_gap_over_50ms=(\d+)"),("pkt_fail",r"pkt_fail=(\d+)"),("und",r" und=(\d+)"),("ovr_frames",r"ovr_frames=(\d+)"),("starved_us",r"starved_us=(\d+)"),("abr_steps_down",r"abr_steps_down=(\d+)"),("flush_frames",r"flush_frames=(\d+)")]:
    m=[int(x) for x in re.findall(p,t)]
    if m: print(f"{n}: first={m[0]} last={m[-1]} delta={m[-1]-m[0]} max={max(m)} n={len(m)}")
ac=re.findall(r"acl_can_send=(\d)",t); print("acl_can_send=0:",ac.count('0'),"of",len(ac))
bk=[int(x) for x in re.findall(r"blocked_ms=(\d+)",t)]
if bk: print("blocked_ms max",max(bk))
fm=[int(x) for x in re.findall(r"fill_min=(\d+)",t) if int(x)<4000000000]
if fm: print("fill_min min",min(fm))
print("live_kbps",sorted(set(re.findall(r"live_kbps=(\d+)",t))),"codec",set(re.findall(r"codec=(\w+)",t)))
for k in ["Pico Link boot","WEDGE","wedge","panic","Hardware_Error","DISCONNECTED","LE CONNECTED","LE conn update","MODE_CHANGE","requested params","ATT MTU","adv ON"]:
    c=len(re.findall(re.escape(k),t))
    if c: print(f"'{k}': {c}")
for l in re.findall(r"ble: (?:LE CONNECTED|LE conn update|MODE_CHANGE|requested params|update requested).*",t)[:8]: print("  ",l.strip()[:150])
m=re.findall(r"ble: st .*",t)
if m: print(m[-1].strip())
up=re.findall(r"tick_count=(\d+)",t)
if up: print("tick_count",up[0],up[-1],"reset?",any(int(b)<int(a) for a,b in zip(up,up[1:])))
