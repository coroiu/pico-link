# Bead pico-link-naq0: PL_CORE1_COMPOSE only. The compose kernel core 1 runs
# must not execute from flash (XIP): it would contend with core 0's code fetch
# on the shared cache, the nli.8 / libldac lesson. Name-based, like
# check_dsp_not_in_flash.cmake. Rust symbols are checked by name fragment:
# `pl_compose_rows666` (the extern "C" entry) and the compositor loop
# `rows666_src`. For the full transitive call-graph check run
# tools/compose-bench/device/c1c_callgraph.py on the ELF.
#
# Inputs: ELF_FILE, NM (set with -D).
if(NOT DEFINED ELF_FILE OR NOT DEFINED NM)
    message(FATAL_ERROR "check_c1c_not_in_flash.cmake: ELF_FILE and NM must both be set")
endif()
execute_process(COMMAND ${NM} ${ELF_FILE} OUTPUT_VARIABLE nm_out RESULT_VARIABLE nm_res)
if(NOT nm_res EQUAL 0)
    message(FATAL_ERROR "check_c1c_not_in_flash.cmake: nm on ${ELF_FILE} failed")
endif()
string(REPLACE "\n" ";" lines "${nm_out}")
set(checked 0)
set(offenders "")
set(seen_entry FALSE)
foreach(line IN LISTS lines)
    if(line MATCHES "^([0-9a-fA-F]+) +[A-Za-z] +(.*(st7789_c1_step|c1_compose|ui_fill_rows666_c1|pl_compose_rows666|st7789_c1_synth_poll|rows666_src).*)$")
        set(addr "${CMAKE_MATCH_1}")
        set(name "${CMAKE_MATCH_2}")
        math(EXPR checked "${checked} + 1")
        if(name MATCHES "veneer")
            # Linker-generated far-call stubs live in flash and are only
            # used by callers that are themselves in flash.
            math(EXPR checked "${checked} - 1")
            continue()
        endif()
        if(name MATCHES "pl_compose_rows666")
            set(seen_entry TRUE)
        endif()
        string(SUBSTRING "${addr}" 0 2 prefix)
        if(prefix STREQUAL "10")
            list(APPEND offenders "${name}@0x${addr}")
        endif()
    endif()
endforeach()
if(NOT seen_entry OR checked LESS 3)
    message(FATAL_ERROR "check_c1c_not_in_flash.cmake: found ${checked} core-1 compose symbols (entry seen: ${seen_entry}); the check would be vacuous")
endif()
if(offenders)
    message(FATAL_ERROR "core-1 compose code is resident in flash (XIP): ${offenders}")
endif()
message(STATUS "pico-link-naq0: ${checked} core-1 compose symbols, none in flash")
