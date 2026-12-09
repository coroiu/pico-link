#!/usr/bin/env python3
"""usage: c1c_callgraph.py <pico_link.elf> [objdump]

Walks the direct call graph (bl / b.w / b targets) from the code core 1 runs
for a compose job (bead pico-link-naq0) and lists every reachable function and
where it lives. Exit 1 if anything reachable sits in flash (0x10......), except the cold
failure paths (panic -> reboot, memset of a failed strip), which only run when
the frame is already lost.
Indirect calls (the `fill` function pointer, dma/spi inlines) are not followed:
st7789_c1_step -> ui_fill_rows666_c1 is added as a root by name.
"""
import re, subprocess, sys
elf = sys.argv[1]
objdump = sys.argv[2] if len(sys.argv) > 2 else "arm-none-eabi-objdump"
dis = subprocess.run([objdump, "-d", "--no-show-raw-insn", elf], capture_output=True, text=True).stdout
funcs, cur = {}, None
for line in dis.splitlines():
    m = re.match(r"^([0-9a-f]+) <(.+)>:$", line)
    if m:
        cur = m.group(2); funcs[cur] = (int(m.group(1), 16), [])
        continue
    m = re.search(r"\b(?:bl|b|b\.w)\s+[0-9a-f]+ <([^>+]+)(?:\+0x[0-9a-f]+)?>", line)
    if cur and m:
        funcs[cur][1].append(m.group(1))
roots = [n for n in funcs if re.search(r"^(pl_compose_rows666|st7789_c1_step|ui_fill_rows666_c1|c1_compose|st7789_c1_synth_poll)$", n)]
seen, stack, bad = {}, list(roots), []
while stack:
    n = stack.pop()
    if n in seen or n not in funcs:
        continue
    addr, calls = funcs[n]
    seen[n] = addr
    cold = re.search(r"panic|rust_begin_unwind|fmt5write|watchdog|reboot|usb_boot|memset|memclr|slice_index_fail", n)
    if 0x10000000 <= addr < 0x20000000 and "veneer" not in n and not cold:
        bad.append((n, addr))
    stack.extend(calls)
    if n.endswith("_veneer"):
        # A linker veneer (SRAM or flash) jumps to the symbol it is named for.
        t = n[: -len("_veneer")]
        stack.append(t[2:] if t.startswith("__") else t)
for n, a in sorted(seen.items(), key=lambda x: x[1]):
    print(f"{a:08x} {'FLASH' if 0x10000000 <= a < 0x20000000 else 'sram '} {n}")
print(f"roots={roots}\nreachable={len(seen)} in_flash={len(bad)}")
sys.exit(1 if bad else 0)
