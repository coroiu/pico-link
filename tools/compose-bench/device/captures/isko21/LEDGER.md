# isko.21 / dv01 666-path panel proof (custom board pico_link_hw, 320x240 ST7789V, 2026-12-10, main 14f80ae6)
- Boot line `board: pico_link_hw`; rb: a666=1 r666=240 (666 path active, not forced 565).
- Mode 3 (PL_SPI_MODE3=ON) 630 s soak, 11 stills: no corruption. Mode 0 vs 3 stills identical content.
- Home blit median: mode0 30.18, mode3 26.17 ms (-4.0). Mode 3 scenes: menu 29.65 settings 29.02 headphones 30.72.
- Mode 0 per-scene log lost (scene_art.py overwrote mode0.log); only Home mode-0 blit is on record. dv01 sacrificial-board mode-0: 33.7/32.9/34.4.
- Art/gradient-art NOT captured: Chrome (pid 29052) holds the device exclusively and a pico-link-helper holds iface 7 (np_send EACCES).
- TE pin: no-connect on the panel connector per pico-link-hw hardware/README.md:460.
- Clips (.mp4) not committed (size).
