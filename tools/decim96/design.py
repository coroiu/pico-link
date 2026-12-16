#!/usr/bin/env python3
"""Designs the 96 -> 48 kHz half-band decimation filter used by firmware/src/decim96.c
(bead pico-link-f1rf.5) and prints the Q15 odd-tap table. Pure stdlib.

63 taps, Kaiser window, beta 8.4 (picked by scan: stopband from 28 kHz is Q15-floor limited, about -79 dB)  Half-band: h[0]=0.5, h[even!=0]=0, h[odd]=sinc*window.
The n=1 tap is nudged so the Q15 taps sum to exactly 32768 (DC gain exactly 1.0).
"""
import math, sys

N_PAIRS = 16          # odd taps 1,3,..,31 -> 16 pairs + centre = 17 multiplies per output
BETA = 8.4

def i0(x):
    s, t, k = 1.0, 1.0, 1
    while t > 1e-14 * s:
        t *= (x / (2 * k)) ** 2
        s += t
        k += 1
    return s

def window(n, half):  # n in [-half, half]
    r = n / half
    return i0(BETA * math.sqrt(max(0.0, 1 - r * r))) / i0(BETA)

taps = []
for j in range(1, 2 * N_PAIRS, 2):
    taps.append(math.sin(math.pi * j / 2) / (math.pi * j) * window(j, 32))
q = [round(t * 32768) for t in taps]
err = 32768 - (16384 + 2 * sum(q))
q[0] += err // 2
resid = 32768 - (16384 + 2 * sum(q))
if resid:
    sys.exit("cannot make DC gain exact (odd residual %d)" % resid)
print("centre = 16384")
print("odd taps (j=1,3,..,31):", q)
