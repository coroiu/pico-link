# 96 kHz toggle: copy (device + web + changelog)

H0 of `pico-link-f1rf.16` (bead `pico-link-f1rf.16.1`), 2026-12-17. Design of record:
`2026-12-17-hires-as-setting.md` rev 2 sec 6. Supersedes the Hi-res strings of
`2026-12-17-hires-ui-copy.md` (v0.19.0), which are deleted, not renamed.
Written with the `ux-copy` skill. **Status: draft for the copy-editor pass**; implementers
(H3 `.4`, H4 `.5`) take strings from the copy-editor's result, not from here.

Pixel widths: summed advances from `core/assets/fonts/*.a4f` through `face(Role).width()` and
`.wrap()` (same method as the phone-pairing doc sec 5), measured in a throwaway core test at
origin/main e34af3a2. Confirm card measure 158 px (240 panel) / 238 px (320 panel); picker footer
and Y pages 182 / 254. Every device string still needs a fit pin in H3.

## 0. Decisions

- **Name: "96 kHz audio"** on every surface (device row, headline, web label, changelog). Not
  "Hi-res" (deleted; it named a mode, this is a switch). Confirm headline uses "96 kHz" only
  because "Turn on 96 kHz audio?" is 175 px against a 158 px line.
- **State words: On / Off**, and **Trying** while a change is pending (the word the class picker
  already uses for a trial).
- **UAC1/UAC2 appear only in Y/help text** (as "Standard (UAC2)" style headings and the web help
  aliases). Never in rows, headlines, confirms or notices.
- **Info text is not where a decision lives.** Per Andreas: the two facts that decide whether to
  turn it on ("only helps with 96 kHz music"; headphones that can't play 96 kHz get 48 kHz) sit
  in the confirm body and the picker footer when the row is focused, and again in Y / web help.
- **Host negotiation** ("the computer picks 48 or 96 kHz; this only offers 96") is stated in Y and
  the web help line, not on the confirm: it changes nothing about the decision, and the confirm
  has 3 lines. It is the answer to "why is it still 48?".
- **Weak link: not mentioned.** Andreas accepts more drops at 96 kHz and the design adds no
  wording. The v0.19.0 changelog's "needs a strong link" line is history. Flag for Andreas: if
  users report skips, that sentence belongs in Y and web help.
- **Carry-over notice for v0.19.0 Hi-res users: none on the device or web; changelog only.**
  They land on Standard with 96 kHz audio On, which is a superset of what they had (the computer
  may now pick 48 where Hi-res forced 96). Nothing breaks and the row shows On. A one-time notice
  would need a new persisted "seen" bit and a notice state for no action the user can take.
  Recommend: changelog line.
- **Web, older firmware (info_ver below 12):** Standard / Compatible only, no switch. Only when
  the dongle reports the old Hi-res class 3 does the card say so (sec 3). No hint for everyone
  else: nothing they run is missing.

## 1. Device strings

Row sits on the USB audio page under the Standard / Compatible picker.

| # | Key | String | Face | Budget | Measured |
|---|---|---|---|---|---|
| 1 | Row label | 96 kHz audio | Row | 160 label | 95 px (Body 86) |
| 2 | Row value, on / off / pending | On / Off / Trying | Body | value | 19 / 23 / 43 px; 95+43 = 138 of 182 |
| 3 | Row note (picker footer while the row is focused) | Only helps with 96 kHz music. Headphones that can't play 96 kHz get 48 kHz. | Small | 182 x 4 | 3 lines at 240 (4 at 158), 2 at 320 |
| 4 | Confirm headline, turning on | Turn on 96 kHz? | Heading | 158 x 2 | 128 px, 1 line |
| 5 | Confirm headline, turning off | Turn off 96 kHz? | Heading | 158 x 2 | 132 px, 1 line |
| 6 | Confirm body, turning on | Only helps with 96 kHz music. It turns off again if it fails. | Small | 158 x 3 | 3 lines (130/**157**/27), 2 at 320. 1 px margin on line 2: pin it |
| 7 | Confirm body, turning off | Audio stops while the dongle restarts. | Small | 158 x 3 | 2 lines (121/90), 1 at 320 |
| 8 | Confirm verb | Restart (unchanged) | | | |
| 9 | Restarting message | unchanged | | | |
| 10 | Revert notice headline | Switch didn't work (unchanged) | | | |
| 11 | Revert notice body, 96 kHz was the change (GET_INFO bit 4) | 96 kHz audio didn't work after two tries. It's off again. | Small | 158 x 3 | 3 lines (140/125/34), 2 at 320. The class-named body stays for class reverts |
| 12 | Y page block heading | 96 kHz audio | Row | 182 | 95 px |
| 13 | Y page block text | Offers 96 kHz to your computer in both modes, and the computer picks 48 or 96 kHz. Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. | Body | 182 | about 9 lines at 240, 6 at 320; the page already scrolls (3 blocks) |
| 14 | Y page block heading with names | Standard (UAC2) and Compatible (UAC1) blocks unchanged; row 12 has no UAC names, row 13 says "both modes" | | | |
| 15 | MAX_SAMPLE_RATE info (changed) | The highest sample rate these headphones accept. They get 96 kHz only when 96 kHz audio is on. | Body | 182 | 4 lines at 240, 3 at 320 |

Notes:
- Row 6, headline 4: a toggle that fails because "the computer didn't start using it" and one
  that crashed early share one body; the notice does not distinguish them (same as today).
- Row 7 omits the revert line: turning off 96 kHz reverts only on a failed boot, and "turns on
  again if it fails" is a surprise nobody needs to read before pressing Restart.
- Row 3 is the same deciding sentence the v0.19.0 picker footer carried ("COPY FINAL"), minus
  the Hi-res name.
- The "A new device may appear" sentence (class switch confirms) is left out of row 6: the
  class does not change, so the computer sees the same device. Needs a check on a Mac: does a
  rate-descriptor change make the host re-create the sound device? If yes, add it back
  (3 lines are full; the revert sentence would go).

## 2. Web strings (UsbModeCard switch)

| # | Key | String |
|---|---|---|
| W1 | Switch label | 96 kHz audio |
| W2 | Switch help (under the label, same line for on and off) | Offers 96 kHz to your computer, which picks 48 or 96 kHz. Only helps with 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz. Works with Standard and Compatible. Standard is also called UAC2, and Compatible is also called UAC1. |
| W3 | Confirm title, on / off | Turn on 96 kHz audio? / Turn off 96 kHz audio? |
| W4 | Confirm meaning (on only) | Only helps with 96 kHz music. Headphones that can't play 96 kHz get 48 kHz. |
| W5 | Confirm restart (existing `confirmRestart`) | The dongle restarts. Audio stops for a few seconds. |
| W6 | Confirm new device (existing) | A connected computer may show the dongle as a new sound device. Afterwards, check its sound output and volume. (needs the Mac check above; drop for the toggle if the device does not change) |
| W7 | Confirm revert (on only) | The dongle keeps 96 kHz audio on once this computer starts using it. After two failed tries, it turns it off again. |
| W8 | Confirm go / cancel (existing) | Turn on and restart / Turn off and restart / Cancel |
| W9 | Checking | Waiting for this computer to start using the dongle again. |
| W10 | Done | 96 kHz audio is now on. / 96 kHz audio is now off. |
| W11 | Reverted (bit 4) | 96 kHz audio didn't work after two tries. It's off again. |
| W12 | Restore review note, firmware without the setting | This firmware doesn't have 96 kHz audio. USB audio stays as it is. |

Class help strings (`USB_COPY.help[2]`, `[1]`) are unchanged from v0.19.0 except that the
`[3]` Hi-res entry, `confirmHires`, `restoreNoHires`'s Hi-res wording and the Hi-res segment
are deleted. `usbModeName`/`usbModeMeaning` lose class 3. W11 reuses the device wording
(rule 11).

### Older firmware (info_ver below 12)

| Dongle reports | Card shows |
|---|---|
| class 1 or 2 | Standard / Compatible only. No switch, no hint. |
| class 3 (v0.19/0.20 Hi-res) | Standard selected, plus the line: **96 kHz audio is on. Update the dongle to change it.** |

Picking Compatible on such a dongle still works (op 27) and drops 96 kHz; no extra copy.

## 3. Changelog (one fact per bullet, under the next release's Changed)

- Hi-res is now a 96 kHz audio switch under Standard and Compatible. It's off by default.
- If you used Hi-res, your dongle now has Standard with 96 kHz audio on.
- The computer picks 48 or 96 kHz. 96 kHz audio only offers it.
- Turning 96 kHz audio on or off restarts the dongle. It turns off again if it doesn't work twice, or if the dongle crashes twice soon after starting.

(The last line mirrors the v0.19.0 wording "crashes within 60 seconds of starting Hi-res, twice
in a row"; keep that exact condition if the copy-editor wants it spelled out.)

## 4. Needs a check

1. Mac: does toggling 96 kHz make the computer show a new sound device (rows 6, W6)?
2. Confirm headline says "96 kHz" while the row says "96 kHz audio" (175 px does not fit
   158). Acceptable, or shorten the row to "96 kHz" everywhere (51 px) and drop "audio"?
   Recommendation: keep "96 kHz audio"; the headline is read next to the row it came from.
3. "Headphones that play LDAC at 96 kHz get 96 kHz" is true only for LDAC; other codecs get 48 or
   44.1 per the live rate (v0.19.0 wording kept; design sec 1-3 unchanged).
4. Bit 4 revert wording assumes the early-crash path also names 96 kHz (design 5.2: yes).
5. Row 6 line 2 has a 1 px margin at 240; H3 must pin it.
