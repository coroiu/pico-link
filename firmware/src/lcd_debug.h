// TEMPORARY panel tuning diagnostic (pico-link-kpmh), PL_DEBUG_REMOTE only,
// not for merge. Console commands:
//   LCDREG <hexcmd> [hexbytes...]   raw ST7789 register write
//   LCDPAT 1|2|3|4|OFF              full-screen test pattern (UI blits held)
//   LCDRESET                        hardware reset + vendor init
//   LCDBL <0..1000>                 backlight permille while a pattern is up
#ifndef PICO_LINK_LCD_DEBUG_H
#define PICO_LINK_LCD_DEBUG_H

#include <stdbool.h>
#include <stdint.h>

// Parses and QUEUES a console line; no SPI traffic here (the caller holds the
// USB lock). Returns false if the line is not an LCD command.
bool pl_lcd_debug_line(const char *line);

// Runs queued commands. Main-loop thread context only: every blit is a
// blocking call from that same context, so SPI/DMA is idle here.
void pl_lcd_debug_service(void);

bool pl_lcd_debug_pattern_active(void);

// Backlight to apply this iteration. `ui_permille` passes through unless a
// pattern is up, when the last Active-tier level (or LCDBL) is held.
uint16_t pl_lcd_debug_backlight(uint16_t ui_permille, bool ui_active);

// True while the panel needs a full-frame blit of the UI; cleared by
// pl_lcd_debug_repainted().
bool pl_lcd_debug_needs_repaint(void);
void pl_lcd_debug_repainted(void);

#endif
