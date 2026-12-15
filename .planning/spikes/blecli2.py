import asyncio, sys, time
from bleak import BleakScanner, BleakClient
DUR=float(sys.argv[1]); MODE=sys.argv[2]   # idle | w1 | w5
CH="0000ff11-0000-1000-8000-00805f9b34fb"
t0=time.time()
def log(m): print(f"[{time.time()-t0:7.1f}] {m}", flush=True)
nn=0; nw=0; nd=0
async def main():
    global nn,nw,nd
    while time.time()-t0 < DUR:
        ts=time.time()
        dev=await BleakScanner.find_device_by_name("PLspike", timeout=15)
        if not dev: log("not found"); continue
        disc=asyncio.Event()
        def on_disc(c): log("DISCONNECTED"); disc.set()
        try:
            async with BleakClient(dev, disconnected_callback=on_disc, timeout=15) as c:
                log(f"CONNECTED after {time.time()-ts:.1f}s mtu={c.mtu_size}")
                if MODE=="w5":
                    def cb(_,d):
                        global nn; nn+=1
                    await c.start_notify(CH, cb)
                while not disc.is_set() and time.time()-t0 < DUR:
                    if MODE=="w5":
                        try: await c.write_gatt_char(CH, bytes(200), response=False); nw+=1
                        except Exception as e: log(f"write err {e}")
                        await asyncio.sleep(0.2)
                    elif MODE=="w1":
                        try: await c.write_gatt_char(CH, bytes(20), response=False); nw+=1
                        except Exception as e: log(f"write err {e}")
                        await asyncio.sleep(1.0)
                    else:
                        await asyncio.sleep(0.5)
                if disc.is_set(): nd+=1
        except Exception as e:
            log(f"conn exc {e}"); nd+=1; await asyncio.sleep(1)
    log(f"DONE notif={nn} writes={nw} disconnects={nd}")
asyncio.run(main())
