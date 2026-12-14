#ifndef PL_FLASH_LOCKOUT_H
#define PL_FLASH_LOCKOUT_H

#include <stdint.h>

// Pico Link firmware -- bead pico-link-nli.2 (epic pico-link-nli, "LDAC
// encoder on core1", G1). Design of record:
// .planning/decisions/2026-09-03-ldac-encoder-on-core1.md sec 6, which
// narrows the older pico-link-15n: only the MULTICORE LOCKOUT half is a
// prerequisite for launching core1 (G3); the RAM-resident USB ISO ISR half
// stays deferred with 15n.
//
// This module makes every flash write in the firmware safe against a
// concurrently-running core1 fetching code/data from the very flash bank
// being erased/programmed, WITHOUT requiring core1 to exist yet. See
// flash_lockout.c's module doc for the full mechanism and why the pico-sdk
// default flash_safety_helper_t is unsuitable here.

// Call once, from core1's entry point, before it does anything else that
// might race a core0 flash write. Registers core1 as a multicore_lockout
// victim (pico/multicore.h) so core0's flash writes can park it safely.
//
// NOT CALLED ANYWHERE YET in this bead -- core1 is not launched until G3
// (pico-link-nli.4). Exists now so G3's core1 entry point has a single,
// correct call to make; wiring it in is that bead's job, not this one.
//
// Precondition this function does NOT and CANNOT enforce, so G3 must:
// core1 must keep interrupts enabled and service its own SIO FIFO IRQ
// promptly for the rest of its life after calling this -- any
// interrupts-off window on core1 can hang a core0 flash write forever
// (mitigated on core0's side by the timeout variants this module uses, but
// a hung core1 is still a dead encoder either way).
void pl_flash_lockout_core1_init(void);

// Diagnostics, read-only, monotonic, never reset. Bumped on EITHER a START
// or an END handshake timeout with core1 -- but the two are NOT the same
// outcome, corrected 2026-09-03 after code review (this header used to say
// "counted, never hang" for both, which is wrong for END):
//   - START timeout: benign and recoverable. core1 never entered
//     multicore_lockout_handler; nothing latches. The write is skipped,
//     the RAM-staged value survives, and firmware execution continues
//     normally -- this counter is the only trace it leaves.
//   - END timeout: FATAL. flash_lockout.c panics into the recorder
//     (naming core1 as the suspect) and reboots before returning, because
//     pico-sdk's lockout_in_progress is now latched true forever with no
//     public reset and the next flash write anywhere would hard_assert
//     with no attribution. See flash_lockout.c's module doc and ADR
//     .planning/decisions/2026-09-03-ldac-encoder-on-core1.md sec 7.1.
//     This counter will therefore never be observed to increment more
//     than once from an END timeout in a given boot -- the boot ends
//     there.
// Zero on a single-core build/boot, and necessarily zero until G3 launches
// core1 -- there is no "other core" to time out on yet. Intended for
// G3/G5's reporter, not wired into one here (out of this bead's scope).
uint32_t pl_flash_lockout_timeout_count(void);

// Flash erase/program operations entered since boot, BTstack's included.
uint32_t pl_flash_lockout_write_count(void);

// Runs `fn(arg)` with XIP safe to disturb: core1 parked and core0 interrupts
// off, through the same flash_safe_execute() path as a flash write, but not
// counted as one. For the BOOTSEL button read (bootsel_button.c). Thread
// context only. Returns a pico error code; on PICO_ERROR_TIMEOUT `fn` did not
// run. `fn` and everything it touches must be in SRAM.
int pl_xip_off_execute(void (*fn)(void *), void *arg);

// pl_xip_off_execute diagnostics: how many ran, how many timed out waiting for
// core1, and for the last one the START handshake time, the whole
// interrupts-off span, and START entry to END return (an upper bound on how
// long core1 was parked).
uint32_t pl_xip_off_count(void);
uint32_t pl_xip_off_timeout_count(void);
uint32_t pl_xip_off_last_start_us(void);
uint32_t pl_xip_off_last_irqoff_us(void);
uint32_t pl_xip_off_last_park_us(void);

// Diagnostics: how many times the REAL multicore-lockout handshake ran
// (as opposed to the single-core interrupts-only fallback). Zero until G3
// launches core1 and calls pl_flash_lockout_core1_init() -- exists so a
// future reporter/test can distinguish "no flash writes happened" from
// "flash writes happened but core1 wasn't up yet to be locked out".
uint32_t pl_flash_lockout_active_count(void);

#endif
