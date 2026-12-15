// Firmware-owned _sbrk (bead pico-link-fl24.3). pico-sdk's _sbrk is weak and
// caps the newlib heap at __StackLimit = the end of RAM. That is only correct
// while the main stack lives entirely in the scratch banks. Now that the stack
// is honest (PICO_STACK_SIZE reaches into main RAM, see CMakeLists.txt), the
// heap must stop at __StackBottom, or malloc could hand out the stack's own
// memory. malloc returns NULL (libldac reports its handle failure) instead.
#include <stdint.h>

#include "stack_guard_logic.h"

extern char end;           // = __end__, set by the linker
extern char __StackBottom; // lowest address of the main stack

void *_sbrk(int incr) {
    static uintptr_t heap_end;
    if (heap_end == 0u) {
        heap_end = (uintptr_t)&end;
    }
    uintptr_t prev = pl_sbrk_step(&heap_end, (intptr_t)incr, (uintptr_t)&__StackBottom);
    return (void *)prev; // (uintptr_t)-1 == (void *)-1, the sbrk failure value
}
