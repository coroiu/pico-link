#!/usr/bin/env python3
"""usage: c1c_callgraph.py <pico_link.elf> [objdump] [--quiet]

Run as a POST_BUILD step when PL_CORE1_COMPOSE=ON (firmware/CMakeLists.txt):
a failing exit fails the build. Walks the direct call graph (every direct branch) from the code core 1 runs
for a compose job (bead pico-link-naq0) and lists every reachable function and
where it lives. Exit 1 if anything reachable sits in flash (0x10......), except the cold
failure paths (panic -> reboot, memset of a failed strip), which only run when
the frame is already lost.
Indirect calls (the `fill` function pointer, dma/spi inlines) are not followed:
st7789_c1_step -> ui_fill_rows666_c1 is added as a root by name.
"""
import re, subprocess, sys
args = [a for a in sys.argv[1:] if a != "--quiet"]
quiet = "--quiet" in sys.argv
elf = args[0]
objdump = args[1] if len(args) > 1 else "arm-none-eabi-objdump"
dis = subprocess.run([objdump, "-d", "--no-show-raw-insn", elf], capture_output=True, text=True).stdout
funcs, cur = {}, None
for line in dis.splitlines():
    m = re.match(r"^([0-9a-f]+) <(.+)>:$", line)
    if m:
        cur = m.group(2); funcs[cur] = (int(m.group(1), 16), [])
        continue
    # Every direct branch: bl, b, b.n, b.w and the conditional forms (a conditional
    # tail call is a call). Same-function targets resolve to the function itself.
    m = re.search(r"\b(?:bl|b)(?:eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le)?(?:\.[nw])?\s+[0-9a-f]+ <([^>+]+)(?:\+0x[0-9a-f]+)?>", line)
    if cur and m:
        funcs[cur][1].append(m.group(1))
roots = [n for n in funcs if re.search(r"^(pl_compose_rows666|st7789_c1_step|ui_fill_rows666_c1|c1_compose|st7789_c1_synth_poll)$", n)]
if "pl_compose_rows666" not in roots or len(roots) < 3:
    print(f"c1c_callgraph: roots missing ({roots}); the check would be vacuous", file=sys.stderr)
    sys.exit(2)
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
    if not quiet:
        print(f"{a:08x} {'FLASH' if 0x10000000 <= a < 0x20000000 else 'sram '} {n}")
print(f"roots={roots}\nreachable={len(seen)} in_flash={len(bad)}")
if len(seen) < 15:
    print(f"c1c_callgraph: only {len(seen)} reachable functions; the walk is vacuous", file=sys.stderr)
    sys.exit(2)
for n, a in bad:
    print(f"c1c_callgraph: core-1 compose reaches {n} at 0x{a:08x} IN FLASH (XIP)", file=sys.stderr)
sys.exit(1 if bad else 0)
