// Logs the live QMI flash window (M0) registers, so the flash clock set by
// boot2_pl_xip.S is visible at boot and after every flash write (bead
// pico-link-r1l6). Thread context, core0.
#ifndef PL_FLASH_CLK_H
#define PL_FLASH_CLK_H

// Logs M0 at boot (debug-remote builds also read the flash JEDEC ID). Call
// before USB, core1 and the radio are up.
void pl_flash_clk_boot_log(void);

// Logs M0 after each new flash write, and whenever it differs from its boot
// value. Cheap; call once per superloop iteration.
void pl_flash_clk_poll(void);

#endif // PL_FLASH_CLK_H
