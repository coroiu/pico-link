# Bead pico-link-fl24.3: fail the build if the main stack and the data/heap
# region disagree. Invoked as a POST_BUILD step on pico_link.
#
# Layout (pico-sdk 2.1.1 memmap_default.ld, rp2350): __StackTop = 0x20082000;
# __StackBottom = __StackTop - PICO_STACK_SIZE. The top 8 KiB of the stack is
# SCRATCH_Y/SCRATCH_X; whatever is left reaches down into main RAM, directly
# below 0x20080000. The newlib heap (firmware _sbrk, src/sbrk_cap.c) runs from
# __end__ up to __StackBottom, and MSPLIM guards __StackBottom.
#
# Rules (all FATAL):
#   1. __bss_end__ <= __StackBottom: the stack never overlaps .data/.bss.
#   2. __end__ + LDAC_RESERVE <= __StackBottom: libldac's handle (~24 KiB, malloc'd
#      at connect) plus slack still fits under the _sbrk cap. Without this the
#      board would build, boot, and fail LDAC at connect.
#
# Inputs (-D): ELF_FILE, NM, LDAC_RESERVE (bytes, default 26624 = 24 KiB + 2 KiB).

if(NOT DEFINED ELF_FILE OR NOT DEFINED NM)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: ELF_FILE and NM must be set")
endif()
if(NOT DEFINED LDAC_RESERVE)
    set(LDAC_RESERVE 26624)
endif()

execute_process(COMMAND ${NM} ${ELF_FILE} OUTPUT_VARIABLE nm_out RESULT_VARIABLE nm_rc)
if(NOT nm_rc EQUAL 0)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: nm on ${ELF_FILE} failed")
endif()

foreach(sym __StackBottom __StackTop __end__ __bss_end__)
    if(nm_out MATCHES "([0-9a-fA-F]+) [A-Za-z] ${sym}\n")
        math(EXPR v "0x${CMAKE_MATCH_1}")
        set(${sym} ${v})
    else()
        message(FATAL_ERROR "check_stack_bss_overlap.cmake: symbol ${sym} not found in ${ELF_FILE}")
    endif()
endforeach()

math(EXPR stack_bytes "${__StackTop} - ${__StackBottom}")
math(EXPR malloc_bytes "${__StackBottom} - ${__end__}")
math(EXPR short_by "${LDAC_RESERVE} - ${malloc_bytes}")
message(STATUS "stack check: stack=${stack_bytes} B, malloc region __end__..__StackBottom=${malloc_bytes} B, libldac reserve=${LDAC_RESERVE} B")

if(__bss_end__ GREATER __StackBottom)
    message(FATAL_ERROR "pico-link-fl24.3: .bss ends at ${__bss_end__} above __StackBottom ${__StackBottom}: the main stack (${stack_bytes} B) overlaps .bss. Shrink PICO_STACK_SIZE or the UI arena (PL_UI_HEAP_NONFB_BYTES).")
endif()
if(malloc_bytes LESS LDAC_RESERVE)
    message(FATAL_ERROR "pico-link-fl24.3: malloc region (__end__ to __StackBottom) is ${malloc_bytes} B, libldac needs ${LDAC_RESERVE} B: short by ${short_by} B. Shrink PL_UI_HEAP_NONFB_BYTES (board.h) by at least that much.")
endif()
