# Bead pico-link-f1rf.8 / fl24: guard the REAL main-stack layout.
# pico-sdk 2.1.1 memmap_default.ld: sp starts at __StackTop (end of SCRATCH_Y,
# 0x20082000) and grows down through SCRATCH_Y+SCRATCH_X. The physical stack is
# [__StackLimit (0x20080000), __StackTop) = 8 KiB regardless of PICO_STACK_SIZE;
# __StackBottom (= __StackTop - PICO_STACK_SIZE) is only a nominal symbol and
# lies inside .bss / the malloc heap. Below __StackLimit sits the end of the
# malloc heap (__end__..__HeapLimit); an overflow walks into it unflagged.
#
# This script:
#   FATAL  if any non-linker symbol lies inside [__StackLimit, __StackTop)
#          (the stack probe paints that whole range -- painting a symbol bricks boot);
#   STATUS the real size, and WARNING (not fatal) that PICO_STACK_SIZE is nominal.
# Inputs: ELF_FILE, NM.
if(NOT DEFINED ELF_FILE OR NOT DEFINED NM)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: ELF_FILE and NM must both be set")
endif()
execute_process(COMMAND ${NM} -n ${ELF_FILE} OUTPUT_VARIABLE out RESULT_VARIABLE rc)
if(NOT rc EQUAL 0)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: nm failed")
endif()
foreach(sym __StackBottom __StackLimit __StackTop __HeapLimit __end__ __bss_end__)
    if(out MATCHES "([0-9a-fA-F]+) +[A-Za-z] +${sym}\n")
        math(EXPR ${sym} "0x${CMAKE_MATCH_1}")
    else()
        message(FATAL_ERROR "check_stack_bss_overlap.cmake: symbol ${sym} not found")
    endif()
endforeach()
math(EXPR real "${__StackTop} - ${__StackLimit}")
math(EXPR nominal "${__StackTop} - ${__StackBottom}")
# Linker-defined range markers that legitimately sit in the scratch banks.
set(allowed __StackLimit __StackTop __HeapLimit __StackOneBottom __StackOneTop
    __scratch_x_start__ __scratch_x_end__ __scratch_x_source__
    __scratch_y_start__ __scratch_y_end__ __scratch_y_source__ __stack __StackBottom
    core1_stack)  # SDK multicore.c's .stack1 buffer (SCRATCH_X): live ONLY if plain
                  # multicore_launch_core1() is linked -- checked just below.
if(out MATCHES " [Tt] multicore_launch_core1\n")
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: plain multicore_launch_core1() is linked, so SDK core1_stack (SCRATCH_X) is live and the stack probe would paint it; use multicore_launch_core1_with_stack (we do: a2dp.c)")
endif()
string(REPLACE "\n" ";" lines "${out}")
set(bad "")
foreach(line IN LISTS lines)
    if(line MATCHES "^([0-9a-fA-F]+) +([A-Za-z]) +([^ ]+)$")
        math(EXPR addr "0x${CMAKE_MATCH_1}")
        set(name ${CMAKE_MATCH_3})
        if(addr GREATER_EQUAL __StackLimit AND addr LESS __StackTop)
            list(FIND allowed ${name} idx)
            if(idx EQUAL -1)
                string(APPEND bad " ${name}@0x${CMAKE_MATCH_1}")
            endif()
        endif()
    endif()
endforeach()
if(NOT bad STREQUAL "")
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: symbols inside the real stack [__StackLimit,__StackTop):${bad}")
endif()
message(STATUS "check_stack_bss_overlap.cmake: real main stack = ${real} bytes (nominal PICO_STACK_SIZE span ${nominal}); no symbol inside it")
if(nominal GREATER real)
    math(EXPR bss_in "${__bss_end__} - ${__StackBottom}")
    message(WARNING "check_stack_bss_overlap.cmake: PICO_STACK_SIZE (${nominal}) is nominal; physical main stack is only ${real} bytes. __StackBottom is inside .bss/heap (.bss end - __StackBottom = ${bss_in}). Overflow past ${real} B enters the malloc heap tail silently (bead fl24).")
endif()
