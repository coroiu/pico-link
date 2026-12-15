import asyncio, sys, time
from bleak import BleakScanner, BleakClient
DUR=float(sys.argv[1]); WRITE=int(sys.argv[2]) if len(sys.argv)>2 else 1
CH="0000ff11-0000-1000-8000-00805f9b34fb"
t0=time.time()
def log(m): print(f"[{time.time()-t0:7.1f}] {m}", flush=True)
n_notif=0; n_wr=0; n_disc=0
async def main():
    global n_notif,n_wr,n_disc
    while time.time()-t0 < DUR:
        ts=time.time()
        log("scanning")
        dev=await BleakScanner.find_device_by_name("PLspike", timeout=15)
        if not dev: log("not found"); continue
        disc=asyncio.Event()
        def on_disc(c): log("DISCONNECTED"); disc.set()
        try:
            async with BleakClient(dev, disconnected_callback=on_disc, timeout=15) as c:
                log(f"CONNECTED after {time.time()-ts:.1f}s mtu={c.mtu_size}")
                def cb(_,d):
                    global n_notif; n_notif+=1
                await c.start_notify(CH, cb)
                while not disc.is_set() and time.time()-t0 < DUR:
                    if WRITE:
                        try:
                            await c.write_gatt_char(CH, bytes(200), response=False); n_wr+=1
                        except Exception as e: log(f"write err {e}")
                    await asyncio.sleep(0.2)
                    if int(time.time()-t0)%30==0: pass
                if disc.is_set(): n_disc+=1
        except Exception as e:
            log(f"conn exc {e}"); n_disc+=1
            await asyncio.sleep(1)
    log(f"DONE notif={n_notif} writes={n_wr} disconnects={n_disc}")
asyncio.run(main())
