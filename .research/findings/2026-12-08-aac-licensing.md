# AAC-LC encoder: licensing and fit (bead pico-link-2tc2.10)

Date: 2026-12-08. Desk research plus static builds on this Mac. No board, no
USB. **This is not legal advice.** Where a question turns on patent claims or
contract terms, it says so and leaves it to a lawyer.

## Answer

- **Copyright: yes.** The Fraunhofer FDK AAC licence allows redistribution in
  source and binary form, and Pico Link already meets its conditions (we publish
  full source free of charge, and NOTICE already lists third-party licences).
  It sits fine next to PolyForm Noncommercial, because PolyForm only governs our
  own code.
- **Patents: probably clear for AAC-LC, not proven.** Fedora's legal team ships
  an LC-only FDK fork and states in writing that it is "no longer encumbered by
  AAC patents". The Via LA patent list is consistent with that: the oldest US
  patents still on it have 2004+ priority dates and are titled for
  SBR/parametric/multichannel/ELD/USAC tools. Nobody (Fedora, Via LA,
  Fraunhofer) publishes a claim-by-claim analysis, and Via LA still sells
  licences that name AAC-LC.
- **Being non-commercial is not a patent defence.** It does not matter if the
  patents have expired. If they have not, "free" does not help (see Judgement).
- **Selling hardware later changes the picture more than shipping AAC does.**
  A seller of end-user AAC encoder products is exactly who Via LA says needs a
  licence: $15,000 one-time fee ($1,000 for small entities), then $0.98/unit
  for the first 500k. Whether a product with only expired patents in it owes
  anything is a question for a lawyer, or for Via LA in writing.

**Recommendation:** use **fdk-aac-free (Fedora's LC-only tree)**, not upstream
FDK. It is the same code Fedora/Red Hat legal cleared, it carries no SBR/PS/
MPEG Surround/ELD code, and it is ~206 KB of flash on our toolchain. Gate AAC
behind a build option and offer only MPEG-2/MPEG-4 AAC-LC object types (no
HE-AAC/ELD bits). Before any commercial sale, get a lawyer's freedom-to-operate
opinion or a written Via LA answer.

## Facts (primary sources)

### Fedora fdk-aac-free

- Spec: https://src.fedoraproject.org/rpms/fdk-aac-free/raw/rawhide/f/fdk-aac-free.spec
  - Version 2.0.3-3 (rebuilt for F45, 2026-07-15), `License: FDK-AAC`,
    `Summary: Third-Party Modified Version of the Fraunhofer FDK AAC Codec
    Library for Android`, maintainer Wim Taymans (Red Hat, PipeWire).
  - Source0: https://wtaymans.fedorapeople.org/fdk-aac-free-2.0.3.tar.gz,
    git `https://cgit.freedesktop.org/~wtay/fdk-aac/log/?h=fedora`.
- `README.fedora` in that tarball, verbatim:
  > This fdk-aac fork is stripped from parts with patent concerns (i.e. HE
  > (High Efficiency) and HEv2 profiles). The Fedora Legal team has approved this
  > fork. https://bugzilla.redhat.com/1501522
- **What is stripped (checked in the tarball):** the directories `libSBRenc`,
  `libSBRdec` (SBR, the HE-AAC tool), `libSACenc` and `libSACdec` (MPEG
  Surround / parametric stereo) are absent. Present: `libAACenc`, `libAACdec`,
  `libFDK`, `libSYS`, `libMpegTPEnc/Dec`, `libPCMutils`, `libDRCdec`,
  `libArithCoding`. The `NOTICE` is byte-identical to upstream mstorsjo/fdk-aac.
- **What Fedora actually said** (review bug
  https://bugzilla.redhat.com/show_bug.cgi?id=1501522, opened 2017-10-12):
  - Comment 2, Tom Callaway (Fedora Legal), 2017-10-12: "We consider the license
    on this package to be Free."
  - Comment 108, Callaway, 2018-10-26: "The FSF issued their determination on
    this license: it is free, but GPL-incompatible."
  - Comment 112, Callaway "with my Fedora Legal hat on", 2019-06-11:
    > We believe that the fdk-aac software codec implementation that we wish to
    > include in Fedora is no longer encumbered by AAC patents. This fact means
    > that Clause 3 in the FDK AAC license is a "no op" ... For this (and only
    > this) specific implementation of fdk-aac, we believe that the FDK AAC
    > license is GPL compatible.
  - Comment 119: Fedora had asked Fraunhofer to amend the licence for this case,
    with "no progress on this front".
  - **Correction to the earlier claim.** Fedora's public wording is "no longer
    encumbered by AAC patents" and "parts with patent concerns (HE, HEv2)". It
    never says "AAC-LC patents expired", gives no dates, and publishes no patent
    analysis. "Expired" is the natural reading, but it is our inference, not
    Fedora's statement.
- Fedora's PipeWire builds against it (`BuildRequires: pkgconfig(fdk-aac)`,
  https://src.fedoraproject.org/rpms/pipewire/raw/rawhide/f/pipewire.spec line 111),
  so Fedora ships A2DP AAC encoding by default.

### FDK-AAC licence (https://raw.githubusercontent.com/mstorsjo/fdk-aac/master/NOTICE)

- © 1995-2018 Fraunhofer. Section 2 conditions, verbatim where it matters:
  - "Redistribution and use in source and binary forms, with or without
    modification, are permitted without payment of copyright license fees".
  - Keep the full licence text in source, and in the docs for binaries.
  - "You must make available free of charge copies of the complete source code
    of the FDK AAC Codec and your modifications thereto to recipients of copies
    in binary form."
  - "You may not charge copyright license fees for anyone to use, copy or
    distribute the FDK AAC Codec software or your modifications thereto."
  - Modified versions must carry dated change notices and be renamed "Third-Party
    Modified Version of the Fraunhofer FDK AAC Codec Library for Android."
- Section 3, verbatim:
  > NO EXPRESS OR IMPLIED LICENSES TO ANY PATENT CLAIMS, including without
  > limitation the patents of Fraunhofer, ARE GRANTED BY THIS SOFTWARE LICENSE.
  > ...
  > You may use this FDK AAC Codec software or modifications thereto only for
  > purposes that are authorized by appropriate patent licenses.
- Section 1 points to Via Licensing (now Via LA) or the individual patent owners
  for patent licences.
- FSF (https://www.gnu.org/licenses/license-list.html#fdk): "a free software
  license as far as it goes. It is incompatible with any version of the GNU
  GPL." It warns about the patent clause and says "It is possible that the
  pertinent patents have expired."

### Via LA AAC pool (https://www.via-la.com/licensing-programs/aac/, fetched 2026-12-08)

- Who needs a licence, from the FAQ: "An AAC patent license is needed by
  manufacturers or developers of end-user encoder and/or decoder products."
  Components or implementations are not covered; the party that puts one into
  an end-user product must take the licence. "License fees are due on the sale
  of encoders and/or decoders only." Bitstreams/content pay nothing.
- Fees: $15,000 one-time ($1,000 for ≤15 employees and <$1M revenue), then per
  unit with annual reset: $0.98 (1-500k), $0.78, $0.68 ... down to $0.10
  (>75M). Stereo is 1 unit, >2 channels is 1.5 units. Term 5 years, renewable.
  Fee page: https://via-la.com/aac-license-fees-structures/ ("the PLA language
  shall govern").
- Coverage: AAC-LC, HE-AAC, HE-AACv2, xHE-AAC, AAC-LD/ELD/ELDv2, Scalable, MPEG-D
  DRC. Essentiality is judged against ISO/IEC 13818-7:2006 (MPEG-2 AAC) and
  14496-3:2009 (MPEG-4 Audio).
- **No free-software, open-source, non-commercial or low-volume exemption is
  stated anywhere** on the program page, FAQ or fee page. The only open-source
  mention is a quote from Android's CDD: implementations "including in open
  source software or shareware, may require patent licenses". There is also a
  30-day trial allowance for licensees.
- Fraunhofer (https://www.iis.fraunhofer.de/en/ff/amm/lizenz/patent.html) still
  lists AAC-LC among licensable technologies, via the pool or bilaterally, and
  says nothing about expiry.

### Via LA patent list (26Q3, https://www.via-la.com/wp-content/uploads/2026/09/26Q3-AAC-Patent-List-website.pdf)

- 98 pages, about 6000 rows. **No expiry dates, and no mapping of patent to
  profile/tool.**
- US entries: 638 (573 utility, 65 reissues). Holders by US count: Dolby 259,
  Fraunhofer 199, Samsung 46, ETRI 25, Philips 18, Sony 18, others.
- The lowest US utility number is **7,391,870**, and only 32 are below
  8,000,000. Sampled the oldest on Google Patents (priority, title):
  - 7391870 (2004, multi-channel output)
  - 7577570 (2007, aliasing from spectral envelope adjustment, i.e. SBR)
  - 7707034 (2005, codec post-filter)
  - 7711552 (2006, complex-modulated filterbank, i.e. QMF/SBR/PS)
  - 7720230 (2004, BCC channel shaping)
  - 7720677 (2006, time-warped MDCT, USAC)
  - 7751572 (2005, residual coding, MPEG Surround)
  - 7788106 (2005, entropy coding with compact codebooks)
  - 7805313 (2004, parametric multichannel)
  - Reissues sampled: RE45277/45339/45526 (low-delay filterbank, ELD),
    RE47180 (bandwidth extension), RE47536/48916/49813 (USAC coding-mode
    transitions), RE49107 (2019).
  - **None of these are 1990s filings, and none of the sampled titles is an
    AAC-LC tool.** That covers 12 of the oldest US numbers plus 8 reissues;
    the other ~600 were not checked.
- MPEG-2 AAC-LC (13818-7, 1997) and MPEG-4 AAC-LC (14496-3, 1999) differ mainly
  in that MPEG-4 LC adds PNS. Both are late-1990s tools. A2DP allows both object
  types (BTstack `avdtp.h:300-306`: `AVDTP_AAC_MPEG2_LC = 1`, `MPEG4_LC`, `LTP`,
  `SCALABLE`, `HE_AAC`, `HE_AACv2`, `HE_AAC_ELDv2`). We found no difference in
  patent position between the two.

### Other encoders

| Encoder | Licence | Arithmetic | Fit for us |
|---|---|---|---|
| fdk-aac-free 2.0.3 (Fedora) | FDK-AAC (free, GPL-incompatible) | fixed point, ARM paths (`FDK_ARM_ARCH`) | **Best.** Quality reference, LC-only tree. **Measured:** 206 KB flash |
| upstream FDK (mstorsjo) | FDK-AAC | fixed point | Same code plus SBR/PS/SAC/ELD, i.e. the in-pool tools we should not ship |
| vo-aacenc (VisualOn, ex-Stagefright) | Apache-2.0 (https://github.com/mstorsjo/vo-aacenc NOTICE) | fixed point | **Measured:** 66 KB flash. Unmaintained since 2017, Android replaced it with FDK, and it is widely regarded as weaker quality (not measured by us). Fallback only |
| FFmpeg native `aac` | LGPL-2.1+ (`libavcodec/aacenc.c` header) | float only (`AV_SAMPLE_FMT_FLTP`) | Poor: float-heavy, and LGPL relinking obligations for a static firmware image |
| FAAC | LGPL | float | Poor, same caveat (already noted in the codecs design) |
| Espressif esp_audio_codec | prebuilt, Espressif | n/a | Not usable on RP2350. Cited only for its CPU figure |

All of these, Apache-2.0 vo-aacenc included, carry the **same patent question**.
The copyright licence of an encoder has no bearing on AAC patents.

### What other open projects do

- **USBPods-Pico2W** (same hardware family, GPL-3.0 plus a section-7 exception
  for FDK; https://github.com/wasdwasd0105/USBPods-Pico2W): ships **full
  upstream FDK** (with libSBRenc/libSACenc) in a public `.uf2` release (V1.0.2,
  2026-08-31) for AAC-LC **and AAC-ELD**. Its README explains the GPL exception
  but makes no patent statement. It also sells a commercial "Full" firmware.
  This shows practice, not clearance.
- **PipeWire** (`spa/plugins/bluez5/a2dp-codec-aac.c:13-24`): builds with FDK, or
  with FAAC plus FAAD. Fedora ships it with fdk-aac-free. **Debian** keeps
  `fdk-aac` in **non-free** (https://tracker.debian.org/pkg/fdk-aac).

## Fit on RP2350 @ 150 MHz

- **Flash, MEASURED** (arm-none-eabi-gcc 15.2, `-mcpu=cortex-m33 -O2`,
  `--gc-sections`, a real encode loop linked: aacEncOpen, LC, 48 kHz stereo,
  256 kbps, LATM). This is the size minus a newlib-nano baseline:
  - fdk-aac-free encoder: .text 143.7 KB + .rodata 62.3 KB = **~206 KB**, .bss
    6.1 KB.
  - vo-aacenc: .text 43.0 KB + .rodata 24.6 KB = **~66 KB**.
  - Scratch build lives outside the repo and is not committed.
- **Heap: REPORTED, not measured.** The USBPods source (`codec_aac.c:5-6,
  196-198`) calls the FDK instance "~100 KB" and says a leaked second instance
  exhausts the heap. Espressif reports 51.4 KB for its own (different) encoder.
  Measuring on the host means executing the third-party build, which the
  sandbox refused here. Next step: a `PL_DIAG_*` boot bench like the LDAC one.
- **CPU: NOT MEASURED, estimate only.**
  - No published FDK figure for any Cortex-M exists (searched).
  - Espressif: 12.9% of an ESP32-S3 for AAC-LC 48 kHz stereo at **90 kbps**, a
    different encoder. The clock is not stated; at 240 MHz that is ~31 MHz.
  - USBPods runs FDK AAC-LC in real time at up to ~234 kbps on RP2350, but at
    **250 MHz / 1.20 V** (`main.c:349-351`). It runs on **core 0** because "FDK-AAC
    hangs on Core 1 (likely internal global state / malloc contention)"
    (`main.c:599-601`). That is an existence proof at 1.67x our clock, not at 150 MHz.
  - Our judgement: FDK LC stereo at 256-320 kbps probably needs 40-90 MHz on an
    M33. That is low confidence. It would likely fit core 1 in place of LDAC
    (LDAC is about 30% of core 1, `.planning/design/2026-09-25-dsp-effects-stage.md:65`).
  - Two risks a bench must settle:
    - (a) 206 KB of code running from XIP flash. libldac in flash was the earlier
      core 1 slowdown, and FDK will not all fit in SRAM next to LDAC.
    - (b) the core 1 hang that USBPods reports.

## Judgement (ours, not sources')

- **Patent expiry logic.** A patent essential to a tool standardised in
  1997/1999 needs priority from before then, so a 20-year term ends by about
  2017-2019. US filings from before June 1995 run 17 years from grant, so a late
  grant could reach a little later. On that reasoning, the pool's AAC-LC
  essential patents have plausibly all expired. The patent list's oldest
  entries (2004+, non-LC titles) and Fedora/Red Hat's 2019 position agree.
  Remaining doubt:
  - the 2006/2009 editions Via LA judges against;
  - continuations, and patents in other countries (the list has many non-US
    entries we did not date);
  - non-essential patents on encoder techniques (psychoacoustics, rate control)
    that FDK might use. A pool list never covers those.
  Only a freedom-to-operate search by a patent lawyer can close these.
- **Non-commercial does not exempt.** Patent rights cover making, using,
  selling, offering and importing, with no general carve-out for free software.
  Some countries exempt private non-commercial *acts* (e.g. Germany PatG §11),
  but publicly distributing a binary is not obviously that. If any patent were
  live, a free public release would not be safe merely for being free.
- **The FDK §3 use clause.** "Use ... only for purposes that are authorized by
  appropriate patent licenses" is a copyright-licence condition. If no patent
  applies (Fedora's position), the condition is a no-op. If one does, a
  non-licensee using FDK may be outside the copyright licence too. The LC-only
  tree is the version where Fedora argues the no-op holds.
- **Selling hardware.** Via LA's terms target exactly that case: an end-user
  encoder product. With LC-only and expired patents, there may be nothing to
  license, but Via LA's pool fee is per product, not per patent. Whether a
  licence is required, or worth taking for safety, is a question for a lawyer
  or for Via LA in writing. Budget, if one is taken: $1,000-15,000 up front
  plus $0.98/unit. Separately, "You may not charge copyright license fees" for
  FDK should be checked against selling devices with it inside. We read it as
  fine (the fee is for the hardware), but that is also a lawyer question.
  PolyForm Noncommercial binds only third parties. Andreas, as copyright holder,
  can sell regardless.

## Could not establish

- Expiry dates and claim scope for any patent essential to AAC-LC. Via LA
  publishes neither, and we did not run an FTO.
- Whether Via LA would charge for an LC-only product today. No public statement
  exists.
- ~~FDK's heap and cycles on our M33 at 150 MHz.~~ Measured, see below.
- Fedora license-data's current entry for FDK-AAC (the gitlab path 404'd). The
  bug thread and README.fedora are the primary record used instead.

## Board bench (2026-12-08, bead pico-link-2tc2.12)

Pimoroni, 150 MHz, core1, fdk-aac-free 2.0.3 (SHA512 `d5dcb11d...524f1`,
matches Fedora's `sources`), -O3, all encoder code in XIP flash, AAC-LC 48 kHz
stereo to LATM, 400 frames per case, DSP debug program 2 (10 bands +
crossfeed). Block = 21.33 ms. Times are encode only, avg / max in ms.
"Loaded" is core0 walking 64 KB of flash continuously, a worst case.

| bitrate | afterburner | core0 idle | core0 loaded |
|---|---|---|---|
| 256k | on | 19.8 / 24.5 | 89.7 / 116.4 |
| 320k | on | 20.0 / 25.9 | 89.7 / 122.8 |
| 256k | off | 11.7 / 14.2 | 44.2 / 54.3 |
| 320k | off | 11.4 / 13.5 | 43.6 / 52.5 |

- DSP adds 3.9 ms per block. Best case (afterburner off, idle) is 73 % mean and
  85 % worst of a block. Loaded is over 200 %.
- Heap: 121.7 KB, all at `aacEncOpen` (AAC module only, 2 channels). Free heap
  below core0's stack reservation: 95 KB at boot, 72 KB with a headset
  connected.
- Stack: 7.8 KB during encode. Live core1 stack is 4 KB.
- Flash: encoder 275 KB (text 201, rodata 71); image +314 KB with the bench.
  Static RAM +3 KB.
- No errors and no core1 hang over 3200 frames.
- XM3 AAC capability: 320000 bit/s max, VBR supported.
- Not measured: encoder hot code in SRAM (no room for it beside the heap), and
  load from the real core0 (expected between the two columns).
- Build: `-DPL_DIAG_AAC_BENCH=ON`, see `firmware/cmake/aac_bench.cmake`. No
  encoder source is committed.

**Reading: do not ship** on this memory layout. A codec row would also need the
quiesce bound reworked: it assumes one encode call under 2 ms.
