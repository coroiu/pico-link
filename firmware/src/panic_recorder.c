// Panic recorder -- bd pico-link-gap.
//
// GOAL (from the bead): a panic handler that records what happened,
// survives the reset, and reports it over CDC on the next boot -- without
// the recording ever being able to compromise recovery.
//
// ORDERING IS THE WHOLE POINT (the bead's own words -- kept verbatim as the
// contract every entry point below has to honour):
//   1. Arm the RP2350 hardware watchdog FIRST, at the top of the handler,
//      with a short timeout. Recovery is then guaranteed by silicon before
//      any recording code runs. If the recording panics, hangs or faults,
//      the watchdog still fires. The recording is strictly best-effort by
//      construction.
//   2. Set a panic-in-progress flag before touching anything else, so a
//      recursive panic is detected rather than looped on.
//   3. Only then record, with the dumbest possible code: no allocation, no
//      locks, no interrupts, no generic machinery that could itself fail.
//   4. Then reboot.
//
// C-FIRST TRANSLATION NOTE: this bead was written 2026-08-27 against the
// embassy-usb / Rust-owns-main() spike (pico-link-8v3.2.7), which the
// 2026-08-27 C-first ADR replaced. Two design specifics needed translating:
//
//   - "an .uninit RAM buffer that cortex-m-rt does not zero at startup"
//     becomes pico-sdk's own `.uninitialized_data` section, reached via the
//     `__uninitialized_ram(group)` macro (pico/platform/sections.h). PROVEN
//     by reading, not assumed: pico_crt0/rp2350/memmap_default.ld places
//     `.uninitialized_data` as a NOLOAD section in RAM, entirely separate
//     from `.data`/`.bss`; pico_crt0/crt0.S's boot-time zero loop (the
//     "Zero out the BSS" block) walks only `__bss_start__` .. `__bss_end__`
//     and the preceding `data_cpy_table` copies only `.data`/`.tdata` from
//     flash -- neither touches `.uninitialized_data` at all. So a variable
//     placed there is untouched by the C runtime's startup path, exactly
//     the property the original Rust design needed from `.uninit`.
//
//   - The watchdog scratch registers carry over unchanged -- RP2350
//     silicon, not Rust-runtime-specific. This is "the contract" tier per
//     the bead, so it gets the strongest guarantee: no allocation, no
//     runtime dependency, works whether the reporting stage is Rust, C, or
//     nothing at all.
//
// STORAGE TIER ADJUSTMENT (also from reading, not assuming): the bead
// specs "8 x 32 bits" of scratch for our payload. hardware_watchdog's own
// watchdog_enable()/watchdog_reboot() (see the SDK's watchdog.c) claim
// scratch[4] as a magic marker and, when watchdog_reboot() is given a
// non-zero pc, scratch[5..7] as a pc/sp handshake -- and this file calls
// both of those functions on every panic. Using scratch[4..7] for our own
// payload would have it silently overwritten by the very calls this file
// makes to arm/trigger the reboot. So the payload tier here is scratch[0..3]
// -- 4 registers, not 8, which happens to be exactly the 4 fields the bead
// actually lists: magic, fault-or-PC address, line number (or CFSR for a
// hardfault -- disambiguated by which magic is set), retry counter.
// LEARNED and logged to the bead.
//
// NOTHING HERE CALLS INTO RUST (pico-link-5am/6o2): this file is reachable
// from interrupt context (the HardFault vector) and must never become a
// second violation of "nothing calls into Rust from interrupt context" --
// it is deliberately pure C, touching only watchdog scratch registers, a
// RAM buffer, and stdio.
#include "panic_recorder.h"

#include <assert.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>

#include "hardware/structs/watchdog.h"
#include "hardware/sync.h"
#include "hardware/watchdog.h"
#include "pico.h"
#include "pico/bootrom.h"
#include "pico/platform/sections.h"

#include "bt_transport.h"

// For pl_wdt_subsys_name() only (the WDT breadcrumb case below) -- no
// circular dependency: watchdog_sup.h does not include this file.
#include "usb_pump.h"
#include "stack_guard_logic.h"
#include "watchdog_sup.h"

// --- Tier 1: the contract -- watchdog scratch[0..3]. ---

// Three panic kinds, one field to hold them because the magic itself
// disambiguates: which kind determines how scratch[2] ("diag") and
// scratch[1] ("address") are meant to be read back.
#define PL_PANIC_MAGIC_RUST 0x504c5250u      // "PLRP" -- Rust panic via pl_ui_panic_hook
#define PL_PANIC_MAGIC_C 0x504c4343u         // "PLCC" -- C-side panic() (PICO_PANIC_FUNCTION)
#define PL_PANIC_MAGIC_HARDFAULT 0x504c4846u // "PLHF" -- a real Cortex-M HardFault exception
#define PL_PANIC_MAGIC_ASSERT 0x504c4153u    // "PLAS" -- plain assert() (bd pico-link-itf)
#define PL_PANIC_MAGIC_STKOF 0x504c534fu     // "PLSO" -- stack-limit (MSPLIM) overflow, bead pico-link-fl24.4
#define PL_PANIC_MAGIC_LOCKOUT 0x504c4c4fu   // "PLLO" -- flash-lockout END timeout, core1 dead (bd pico-link-nli.2)

// Short enough that a wedged recording path still recovers well inside the
// "a bare *** PANIC *** cost a whole session" territory this bead exists to
// avoid; long enough that the bounded, allocation-free recording below
// (a handful of scratch writes plus a capped byte copy) always finishes
// first in the non-recursive case.
#define PL_PANIC_WATCHDOG_TIMEOUT_MS 500u

// --- Tier 2: best-effort -- uninitialized RAM, may be clobbered by bootrom
// code if the BOOTSEL fallback path is ever taken. Never relied on for
// recovery; only for the message text on the next normal boot.
#define PL_PANIC_MSG_CAP 220u
static char __uninitialized_ram(s_panic_msg)[PL_PANIC_MSG_CAP];

// The end of every funnel below: radio off, then reset at once (delay 0). The
// kill sits right before the reset, with interrupts off, so the cyw43 driver
// never runs against an unpowered chip and panics a second time -- which the
// retry counter would turn into BOOTSEL. Interrupts off covers this core; for
// a core 1 crash, core 0 only has the instant before the reset. Register writes
// only.
static void __attribute__((noreturn)) pl_panic_kill_radio_and_reboot(void) {
    (void)save_and_disable_interrupts();
    pl_bt_transport_radio_kill();
    watchdog_reboot(0, 0, 0);
    while (true) {
        tight_loop_contents();
    }
}

// --- Recording (step 3) -- no allocation, no locks, no interrupts. ---

static void pl_panic_record_message(const uint8_t *msg, uintptr_t len) {
    uintptr_t n = len;
    if (n > PL_PANIC_MSG_CAP - 1) {
        n = PL_PANIC_MSG_CAP - 1;
    }
    for (uintptr_t i = 0; i < n; i++) {
        s_panic_msg[i] = (char)msg[i];
    }
    s_panic_msg[n] = '\0';
}

// Steps 1+2+3+4, shared by every entry point below. `magic` selects the
// panic kind; `address` is the fault/PC address (0 if not applicable);
// `diag` is the line number (Rust) or CFSR (HardFault) -- meaning depends
// on `magic`. `msg`/`len` may be NULL/0 (the HardFault path has no
// formatted message, only the register dump already folded into
// `address`/`diag`).
static void __attribute__((noreturn))
pl_panic_arm_record_and_reboot(uint32_t magic, uint32_t address, uint32_t diag, const uint8_t *msg, uintptr_t len) {
    // Step 1 -- FIRST, before anything else is touched: arm the watchdog.
    // From this instant, recovery is guaranteed by silicon within
    // PL_PANIC_WATCHDOG_TIMEOUT_MS regardless of what happens below --
    // including if the code below itself panics, hangs, or faults.
    watchdog_enable(PL_PANIC_WATCHDOG_TIMEOUT_MS, /*pause_on_debug=*/false);

    // Step 2 -- the panic-in-progress flag IS the retry counter: it is read
    // before anything else is touched, and a non-zero value means a
    // previous panic's record was never reported-and-cleared by
    // pl_panic_report_and_clear() on the boot that followed it -- i.e. this
    // is a recursive/unresolved panic, not a fresh one.
    uint32_t retry = watchdog_hw->scratch[3];
    if (retry != 0) {
        // Unresolved. Don't attempt to record or warm-reboot a second time
        // -- go straight to the USB bootloader so the board degrades to
        // flashable instead of looping forever between panic and re-panic.
        // reset_usb_boot() is noreturn and does not depend on anything this
        // file has touched; the watchdog armed above is a moot backstop
        // here (reset_usb_boot should not itself hang) but arming it first
        // cost nothing and stays correct if it somehow did.
        // Radio off too (see pl_panic_kill_radio_and_reboot).
        (void)save_and_disable_interrupts();
        pl_bt_transport_radio_kill();
        reset_usb_boot(0, 0);
        while (true) {
            tight_loop_contents();
        }
    }
    watchdog_hw->scratch[3] = 1;

    // Step 3 -- record. Plain scratch writes, then a capped byte copy.
    watchdog_hw->scratch[0] = magic;
    watchdog_hw->scratch[1] = address;
    watchdog_hw->scratch[2] = diag;
    if (msg != NULL && len > 0) {
        pl_panic_record_message(msg, len);
    } else {
        s_panic_msg[0] = '\0';
    }

    // Step 4 -- reboot. pc=0 means "normal boot", i.e. the regular flash
    // boot path back into our own firmware (see watchdog_reboot()'s doc
    // comment) -- NOT BOOTSEL -- so pl_panic_report_and_clear() gets to run
    // on the way back up and the record actually gets reported. The watchdog
    // armed in step 1 is still the backstop.
    pl_panic_kill_radio_and_reboot();
}

void pl_panic_record_rust(const uint8_t *msg, uintptr_t len) {
    pl_panic_arm_record_and_reboot(PL_PANIC_MAGIC_RUST, 0, 0, msg, len);
}

// --- Watchdog supervisor breadcrumb (bead pico-link-ufh) ---
//
// Deliberately does NOT call pl_panic_arm_record_and_reboot() above: that
// function writes scratch[3] (the panic recorder's retry/BOOTSEL-escalation
// flag) and, on a non-zero retry, calls reset_usb_boot(). A watchdog trip
// must never poison scratch[3] -- doing so would misdiagnose the NEXT
// genuine panic as "recursive, unresolved" and route it to BOOTSEL in a
// user's hands -- and must never itself reach BOOTSEL either. So this is a
// separate, narrower entry point: scratch[0..2] only, plain
// watchdog_reboot(0, 0, ...) (pc=0 -> regular flash boot, not BOOTSEL).
void __attribute__((noreturn)) pl_panic_record_watchdog_stale(uint32_t subsys, uint32_t stale_ms) {
    watchdog_hw->scratch[0] = PL_PANIC_MAGIC_WDT;
    watchdog_hw->scratch[1] = subsys;
    watchdog_hw->scratch[2] = stale_ms;
    // scratch[3] deliberately untouched.
    pl_panic_kill_radio_and_reboot();
}

void __attribute__((noreturn)) pl_panic_record_bt_wedge(uint32_t blocked_ms, const char *msg, uintptr_t len) {
    pl_panic_record_message((const uint8_t *)msg, len);
    watchdog_hw->scratch[0] = PL_PANIC_MAGIC_BT_WEDGE;
    watchdog_hw->scratch[1] = 0;
    watchdog_hw->scratch[2] = blocked_ms;
    pl_panic_kill_radio_and_reboot();
}

// --- Multicore flash-lockout END-handshake timeout (bead pico-link-nli.2)
// -- see panic_recorder.h's doc comment for why this is fatal-with-no-retry
// rather than counted-and-skipped like a START timeout. Unlike the watchdog
// breadcrumb above, this DOES go through the full
// pl_panic_arm_record_and_reboot() path (retry counter, BOOTSEL escalation
// on an unresolved second panic) -- this is a genuine panic, not a
// supervised heartbeat trip, and a second flash write racing a wedged core1
// deserves the same "give up on warm reboot, go flashable" treatment as any
// other unresolved fault. ---
static const char s_lockout_msg[] = "flash lockout END handshake timed out -- core1 wedged in multicore_lockout_handler";

void __attribute__((noreturn)) pl_panic_record_flash_lockout_end_timeout(void) {
    pl_panic_arm_record_and_reboot(PL_PANIC_MAGIC_LOCKOUT, 0, 0, (const uint8_t *)s_lockout_msg,
                                    sizeof(s_lockout_msg) - 1);
}

// --- C-side panic() entry point (PICO_PANIC_FUNCTION, wired in
// CMakeLists.txt) -- this is the path that produced the bare "*** PANIC ***"
// with zero further context on 2026-08-28 (pico_platform_panic/panic.c:65).
// Fixing that exact failure mode is this function's whole job. ---
void __attribute__((noreturn)) __printflike(1, 0) pl_panic_c_hook(const char *fmt, ...) {
    // Step 1 -- FIRST statement, before fmt/args are touched at all: arm
    // the watchdog. `fmt` and any %s arguments are exactly what a
    // memory-corruption panic can hand us as bad pointers, and vsnprintf
    // below walks them -- code review finding (2026-08-28): this must not
    // run before the watchdog is armed, or a bad pointer here hangs with no
    // recovery guarantee at all. The second watchdog_enable() inside
    // pl_panic_arm_record_and_reboot() is idempotent and harmless.
    watchdog_enable(PL_PANIC_WATCHDOG_TIMEOUT_MS, /*pause_on_debug=*/false);

    // A fixed stack buffer, not anything allocator-backed -- a panic is
    // exactly the moment the allocator (if this build even has a C one;
    // ui-ffi's is Rust-side and unrelated) might be the thing that's
    // broken. vsnprintf itself performs no allocation.
    char buf[PL_PANIC_MSG_CAP];
    int n = 0;
    if (fmt != NULL) {
        va_list args;
        va_start(args, fmt);
        n = vsnprintf(buf, sizeof(buf), fmt, args);
        va_end(args);
        if (n < 0) {
            n = 0;
        } else if ((size_t)n > sizeof(buf) - 1) {
            n = (int)sizeof(buf) - 1;
        }
    }
    // The caller's return address (i.e. roughly where in pico-sdk/our code
    // panic() was invoked from) is the closest thing to a "PC" available
    // here -- pico-sdk's panic() is a naked asm forwarder, so this is its
    // own return address, not a deeper frame, but it is still more than
    // the bare banner gave us before.
    uint32_t caller = (uint32_t)(uintptr_t)__builtin_return_address(0);
    pl_panic_arm_record_and_reboot(PL_PANIC_MAGIC_C, caller, 0, (const uint8_t *)buf, (uintptr_t)n);
}

// --- assert() entry point (bd pico-link-itf) -- newlib's __assert_func is
// WEAK (pico_clib_interface/newlib_interface.c:163) and this strong
// definition overrides it at link time. Unlike panic()/PICO_PANIC_FUNCTION,
// plain assert() does NOT go through pl_panic_c_hook above at all -- it is
// a wholly separate newlib code path. Left unoverridden it prints once and
// calls _exit(1), which (PICO_ENTER_USB_BOOT_ON_EXIT is not defined in this
// project) spins forever in a bare __breakpoint() loop with NO watchdog
// ever armed -- the exact silent-hang failure mode this file exists to
// close.
//
// CORRECTION (2026-09-01, bead pico-link-at3): this comment used to claim
// NDEBUG is not defined anywhere in firmware/CMakeLists.txt and that
// assert() is therefore live in the shipped (default) build. THAT IS
// WRONG -- verified 2026-08-29 by rebuilding bare and reading flags.make.
// firmware/CMakeLists.txt sets no CMAKE_BUILD_TYPE, and pico-sdk's
// pico_pre_load_toolchain.cmake:5-11 forces CMAKE_BUILD_TYPE=Release
// whenever the caller leaves it unset. A Release build defines NDEBUG, so
// assert() IS ELIDED PROJECT-WIDE in the default build -- ours,
// pico-sdk's, BTstack's and TinyUSB's alike -- and this override is DEAD
// CODE there. The override still matters: it is what protects a Debug
// build (`cmake -DCMAKE_BUILD_TYPE=Debug`), which is the one you reach for
// when debugging on device and where assert() is genuinely reachable.
// Signature must match newlib's exactly (see <assert.h>) or this override
// does not link against the weak symbol's call sites. ---
void __attribute__((noreturn)) __assert_func(const char *file, int line, const char *func, const char *failedexpr) {
    // Step 1 -- FIRST statement, before file/func/failedexpr are touched at
    // all: arm the watchdog. Same reasoning as pl_panic_c_hook above --
    // these are exactly the pointers a memory-corruption-triggered assert
    // can hand us as garbage, and the formatting below walks them. Treat
    // every one of them as untrusted and bound every read.
    watchdog_enable(PL_PANIC_WATCHDOG_TIMEOUT_MS, /*pause_on_debug=*/false);

    // A fixed stack buffer, not anything allocator-backed, same as
    // pl_panic_c_hook. snprintf itself performs no allocation and is
    // bounded by sizeof(buf) regardless of how long (or how bogus) the
    // input strings are -- it will still walk a bad pointer until it finds
    // a NUL or hits the field width, same residual risk pl_panic_c_hook
    // already accepts for panic()'s fmt/args, and the watchdog armed above
    // is exactly the backstop for that.
    char buf[PL_PANIC_MSG_CAP];
    int n = snprintf(buf, sizeof(buf), "assert \"%s\" failed: %s:%d%s%s",
                      failedexpr != NULL ? failedexpr : "?",
                      file != NULL ? file : "?",
                      line,
                      func != NULL ? " in " : "",
                      func != NULL ? func : "");
    if (n < 0) {
        n = 0;
    } else if ((size_t)n > sizeof(buf) - 1) {
        n = (int)sizeof(buf) - 1;
    }

    // Same "closest thing to a PC available here" rationale as
    // pl_panic_c_hook -- the caller's return address, i.e. roughly where
    // assert() was invoked from.
    uint32_t caller = (uint32_t)(uintptr_t)__builtin_return_address(0);
    pl_panic_arm_record_and_reboot(PL_PANIC_MAGIC_ASSERT, caller, (uint32_t)line, (const uint8_t *)buf, (uintptr_t)n);
}

// --- HardFault entry point (weak isr_hardfault, pico_crt0/crt0.S) -- a
// real Cortex-M exception, not an assert. Deliberately does NOT call into
// pl_panic_arm_record_and_reboot()'s vsnprintf-using sibling above: this
// runs in interrupt/handler context off whatever stack the fault interrupted,
// so the C part below (pl_hardfault_record) sticks to the same
// register-writes-only recording the bead specifies, no library calls. ---

// Naked trampoline: figures out which stack (MSP or PSP) held the
// exception frame from bit 2 of EXC_RETURN in LR, then hands its base to
// pl_hardfault_record as r0. Standard ARMv8-M idiom for reading the
// hardware-stacked frame (r0-r3, r12, lr, pc, xpsr) from a fault handler.
//
// Bead pico-link-fl24.4: a stack-limit fault (MSPLIM, CFSR.STKOF) leaves SP at
// the limit; any push on that stack -- including pl_hardfault_record's own
// frame -- would violate the limit again, i.e. a HardFault inside the HardFault:
// lockup. So the very first thing, before a single push, is to read CFSR and, on
// STKOF, clear MSPLIM and move SP to this core's private emergency stack. Only
// registers r0-r2 are touched. The stacked frame is not trusted (the hardware
// does not guarantee it was written), so the old SP is handed over as-is.
extern uint8_t pl_stkof_emerg_stack[PL_STKOF_CORES * PL_STKOF_EMERG_BYTES];

void __attribute__((noreturn, used)) pl_stkof_record(uint32_t fault_sp);

// The asm below hard-codes these (basic asm in a naked function cannot take operands);
// tie each literal to stack_guard_logic.h so a header change breaks the build.
_Static_assert(PL_CFSR_STKOF_BIT == 0x100000u, "isr_hardfault: tst #0x100000 = PL_CFSR_STKOF_BIT");
_Static_assert(PL_STKOF_CORES == 2u, "isr_hardfault: cmp r1,#1 / movs r1,#1 clamp = PL_STKOF_CORES - 1");
_Static_assert(PL_STKOF_EMERG_BYTES == (1u << 8), "isr_hardfault: lsls #8 = PL_STKOF_EMERG_BYTES");

void __attribute__((naked)) isr_hardfault(void) {
    __asm volatile(
        "ldr r0, =0xE000ED28    \n" // SCB->CFSR
        "ldr r0, [r0]           \n"
        "tst r0, #0x100000      \n" // UFSR.STKOF = CFSR bit 20 (PL_CFSR_STKOF_BIT)
        "beq 3f                 \n"
        "movs r1, #0            \n"
        "msr msplim, r1         \n" // lift the limit before any push
        "mov r0, sp             \n" // faulting SP, argument to pl_stkof_record
        "ldr r1, =0xD0000000    \n" // SIO->CPUID
        "ldr r1, [r1]           \n"
        "cmp r1, #1             \n" // clamp a corrupt id to core 1 (pl_stkof_emerg_top)
        "bls 4f                 \n"
        "movs r1, #1            \n"
        "4: adds r1, r1, #1     \n"
        "lsls r1, r1, #8        \n" // (core + 1) * PL_STKOF_EMERG_BYTES (256)
        "ldr r2, =pl_stkof_emerg_stack \n"
        "add r2, r1             \n"
        "mov sp, r2             \n"
        "b pl_stkof_record      \n"
        "3: movs r0, #4         \n"
        "mov r1, lr             \n"
        "tst r0, r1             \n"
        "beq 1f                 \n"
        "mrs r0, psp            \n"
        "b 2f                   \n"
        "1: mrs r0, msp         \n"
        "2: b pl_hardfault_record \n"
        ".ltorg                  \n");
}

// 8-byte aligned by the AAPCS requirement on exception stacks.
uint8_t pl_stkof_emerg_stack[PL_STKOF_CORES * PL_STKOF_EMERG_BYTES] __attribute__((aligned(8)));

// Runs on the 256 B emergency stack. Same watchdog-first / retry-counter policy
// as pl_panic_arm_record_and_reboot, but hand-flattened: no snprintf, no message
// copy (the report prints the core from `diag`), nothing that could outgrow 256 B.
void __attribute__((noreturn, used)) pl_stkof_record(uint32_t fault_sp) {
    watchdog_enable(PL_PANIC_WATCHDOG_TIMEOUT_MS, /*pause_on_debug=*/false);
    uint32_t core = get_core_num();
    if (watchdog_hw->scratch[3] != 0) {
        // Unresolved previous panic: degrade to flashable, as every other kind does.
        (void)save_and_disable_interrupts();
        pl_bt_transport_radio_kill();
        reset_usb_boot(0, 0);
        while (true) {
            tight_loop_contents();
        }
    }
    watchdog_hw->scratch[3] = 1;
    watchdog_hw->scratch[0] = PL_PANIC_MAGIC_STKOF;
    watchdog_hw->scratch[1] = fault_sp;
    watchdog_hw->scratch[2] = core;
    s_panic_msg[0] = '\0';
    pl_panic_kill_radio_and_reboot();
}

// CFSR (Configurable Fault Status Register) -- SCB->CFSR, address fixed by
// the Cortex-M architecture, read directly rather than pulling in a CMSIS
// device header this project doesn't otherwise use.
#define PL_SCB_CFSR (*(volatile uint32_t *)0xE000ED28u)

// `frame` points at the hardware-stacked {r0, r1, r2, r3, r12, lr, pc,
// xpsr}; the stacked pc (frame[6]) is the faulting instruction address.
// No stdio, no printf, no format buffer -- register reads and scratch
// writes only, per the bead's "dumbest possible" requirement for code that
// runs this close to a real fault.
void __attribute__((noreturn)) pl_hardfault_record(uint32_t *frame) {
    // Step 1 -- FIRST statement, before frame is dereferenced: arm the
    // watchdog. Code review finding (2026-08-28): a HardFault caused by
    // stack corruption is exactly the case where `frame` itself may be
    // invalid, and a second fault at HardFault priority is a Cortex-M
    // lockup -- with no watchdog armed yet, silicon does not guarantee
    // recovery from that. This call itself only touches fixed MMIO/scratch
    // registers, never `frame`, so it is safe to run before frame[6] below.
    watchdog_enable(PL_PANIC_WATCHDOG_TIMEOUT_MS, /*pause_on_debug=*/false);

    uint32_t faulting_pc = frame[6];
    uint32_t cfsr = PL_SCB_CFSR;

    // bd pico-link-nli.6 (G5, core1 panic observability): CFSR alone says
    // PRECISERR/IMPRECISERR/INVSTATE/etc but throws away BFAR (the actual
    // bad address) and, critically for this epic, WHICH CORE faulted --
    // exactly the two facts Tex's desk-and-hardware round on pico-link-gmy
    // needed to attribute two real core1 faults that were otherwise
    // invisible to this recorder (0x10002d18/CFSR 0x8200 -- a precise bus
    // error inside pl_a2dp_fill_inner's TX-ring fill; 0x2000b764/CFSR
    // 0x00020000 -- an INVSTATE branch into .bss off a smashed stacked LR).
    // Reused verbatim from that branch (e2055be), just no longer gated
    // behind PL_BOOTSEL_TRAP -- this is not a debug-only affordance, it is
    // the whole point of this bead. Hand-rolled hex only: no printf, no
    // library call, no allocation -- this runs in HardFault handler
    // context off whatever stack the fault interrupted, and the same "no
    // pl_log from core1" invariant (design doc sec 4.3 item 4) applies
    // doubly hard here since pl_log takes a critical section this context
    // must never enter.
    {
        uint32_t vals[4] = {
            *(volatile uint32_t *)0xE000ED38u, // BFAR
            (uint32_t)(uintptr_t)frame,        // exception frame / SP
            frame[5],                          // stacked LR
            get_core_num(),                    // which core faulted
        };
        static const char kLbl[4] = {'B', 'S', 'L', 'C'};
        char m[4 * 11 + 1];
        int o = 0;
        for (int v = 0; v < 4; v++) {
            m[o++] = kLbl[v];
            m[o++] = '=';
            for (int nib = 7; nib >= 0; nib--) {
                uint32_t d = (vals[v] >> (nib * 4)) & 0xFu;
                m[o++] = (char)(d < 10u ? ('0' + d) : ('a' + (d - 10u)));
            }
            m[o++] = ' ';
        }
        m[o] = '\0';
        pl_panic_arm_record_and_reboot(PL_PANIC_MAGIC_HARDFAULT, faulting_pc, cfsr, (const uint8_t *)m,
                                        (uintptr_t)o);
    }
}

// --- Reporting, next boot (main() calls this early) ---

bool pl_panic_record_pending(void) {
    uint32_t magic = watchdog_hw->scratch[0];
    return magic == PL_PANIC_MAGIC_RUST || magic == PL_PANIC_MAGIC_C || magic == PL_PANIC_MAGIC_HARDFAULT ||
           magic == PL_PANIC_MAGIC_ASSERT || magic == PL_PANIC_MAGIC_WDT || magic == PL_PANIC_MAGIC_LOCKOUT ||
           magic == PL_PANIC_MAGIC_BT_WEDGE || magic == PL_PANIC_MAGIC_STKOF;
}

void pl_panic_report_and_clear(void) {
    // Gated on our own magic alone, NOT watchdog_caused_reboot() -- code
    // review finding (2026-08-28): on RP2350 that also requires
    // rom_get_last_boot_type() == BOOT_TYPE_NORMAL (hardware_watchdog/
    // watchdog.c), which is false on the very first boot of freshly
    // reflashed firmware (that boot's type is BOOT_TYPE_FLASH_UPDATE) --
    // exactly the boot that follows this file's own reset_usb_boot()
    // recovery path. Gating on it meant returning early without clearing
    // scratch[3], leaving the retry flag set to 1 so the *next* genuine,
    // unrelated panic was misdiagnosed as recursive and skipped recording
    // entirely -- the very failure mode this bead exists to fix.
    //
    // Magic alone is NOT safe either, and this function must still clear
    // scratch[0..3] before returning on the early-return path below.
    // Measured 2026-09-03 (bead pico-link-1cp): the RP2350 boot ROM
    // CLOBBERS the watchdog scratch registers across a BOOTSEL reflash --
    // scratch[3] read back as 0x00000975 and 0x00000978 on two separate
    // reflashes, neither zero nor one of our magics. A genuine cold boot
    // (actual power-on reset) does reliably read scratch[0] as 0 --
    // scratch lives in the always-on domain and is retained across warm/
    // watchdog/software resets -- but the boot that follows a BOOTSEL
    // reflash is NOT a power-on reset, and it can leave scratch[0] holding
    // ROM garbage that also matches none of our magics, landing in this
    // same early-return branch. Previously this branch returned without
    // clearing anything, leaving whatever garbage the ROM left in
    // scratch[3] in place; pl_panic_arm_record_and_reboot()'s retry test
    // (scratch[3] != 0) then misdiagnoses the very next unrelated panic --
    // of any kind, on any boot -- as recursive/unresolved and routes it
    // straight to reset_usb_boot() with no record and no report. Clearing
    // scratch[0..3] here, unconditionally, on every early-return path,
    // closes that hole.
    uint32_t magic = watchdog_hw->scratch[0];
    if (!pl_panic_record_pending()) {
        watchdog_hw->scratch[0] = 0;
        watchdog_hw->scratch[1] = 0;
        watchdog_hw->scratch[2] = 0;
        watchdog_hw->scratch[3] = 0;
        return;
    }

    uint32_t address = watchdog_hw->scratch[1];
    uint32_t diag = watchdog_hw->scratch[2];

    // Bead pico-link-okx (F2b): converted from raw printf() to pl_log() --
    // printf() went straight to stdio, blocking on a host that hadn't
    // attached yet (exactly the case right after boot). pl_log() pushes
    // into the byte ring instead and returns immediately; the superloop's
    // pl_log_ring_drain() (now bounded and non-blocking itself, F2) writes
    // it out whenever a host is actually listening. This is also why the
    // #define printf poison macro below usb_pump.h's include doesn't fire
    // here any more.
    pl_log("\r\n=== pico_link PANIC RECORD (previous boot) ===\r\n");
    switch (magic) {
        case PL_PANIC_MAGIC_RUST:
            pl_log("kind: Rust panic (ui-ffi)\r\n");
            pl_log("message: %s\r\n", s_panic_msg);
            break;
        case PL_PANIC_MAGIC_C:
            pl_log("kind: C panic()\r\n");
            pl_log("caller return address: 0x%08lx\r\n", (unsigned long)address);
            pl_log("message: %s\r\n", s_panic_msg);
            break;
        case PL_PANIC_MAGIC_ASSERT:
            pl_log("kind: assert()\r\n");
            pl_log("caller return address: 0x%08lx\r\n", (unsigned long)address);
            pl_log("line: %lu\r\n", (unsigned long)diag);
            pl_log("message: %s\r\n", s_panic_msg);
            break;
        case PL_PANIC_MAGIC_HARDFAULT:
            pl_log("kind: HardFault\r\n");
            pl_log("faulting PC: 0x%08lx\r\n", (unsigned long)address);
            pl_log("CFSR: 0x%08lx\r\n", (unsigned long)diag);
            // bd pico-link-nli.6 (G5): BFAR/frame-SP/stacked-LR/core, see
            // pl_hardfault_record. s_panic_msg holds the hand-rolled hex
            // "B=... S=... L=... C=..." string; C is the field that
            // answers "did core1 fault" directly instead of by inference.
            pl_log("regs (B=BFAR S=frame/SP L=stacked_LR C=core): %s\r\n", s_panic_msg);
            break;
        case PL_PANIC_MAGIC_WDT:
            pl_log("kind: watchdog supervisor -- stale subsystem\r\n");
            pl_log("subsystem: %s (id %lu)\r\n", pl_wdt_subsys_name((pl_wdt_subsys_t)address), (unsigned long)address);
            pl_log("observed staleness: %lums\r\n", (unsigned long)diag);
            break;
        case PL_PANIC_MAGIC_BT_WEDGE:
            pl_log("kind: Bluetooth media path wedged -- rebooted to recover\r\n");
            pl_log("blocked with no send grant: %lums\r\n", (unsigned long)diag);
            pl_log("message: %s\r\n", s_panic_msg);
            break;
        case PL_PANIC_MAGIC_STKOF:
            pl_log("kind: stack overflow core %lu\r\n", (unsigned long)diag);
            pl_log("SP at the limit: 0x%08lx (stacked PC unreliable)\r\n", (unsigned long)address);
            break;
        case PL_PANIC_MAGIC_LOCKOUT:
            pl_log("kind: flash lockout END handshake timeout (core1 suspect)\r\n");
            pl_log("message: %s\r\n", s_panic_msg);
            break;
        default:
            break;
    }
    pl_log("=== end panic record ===\r\n\r\n");

    // Clear the record -- both tiers -- so a genuinely new, unrelated panic
    // later is treated as a fresh one (retry counter back to 0) rather than
    // immediately routed to BOOTSEL as "unresolved".
    watchdog_hw->scratch[0] = 0;
    watchdog_hw->scratch[1] = 0;
    watchdog_hw->scratch[2] = 0;
    watchdog_hw->scratch[3] = 0;
    s_panic_msg[0] = '\0';
}
