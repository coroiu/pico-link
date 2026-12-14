# Bead pico-link-24wp.9 (design .planning/design/2026-12-06-psram-bringup.md
# sec 4 task 3): fail the build if any PSRAM QMI direct-mode function lands in
# flash (0x10xxxxxx). Direct mode turns XIP off, so code running from flash
# while it is on fetches garbage. Sibling of check_dsp_not_in_flash.cmake and
# uses the same method: every psram.c function that runs while direct mode is
# on is prefixed `pl_psram_rt_` and marked __no_inline_not_in_flash_func, and
# this script checks the final ELF's symbol table by that name prefix.
#
# Inputs (set by the caller via -D):
#   ELF_FILE -- path to the final linked pico_link.elf
#   NM       -- cross nm (CMAKE_NM)

if(NOT DEFINED ELF_FILE OR NOT DEFINED NM)
    message(FATAL_ERROR "check_psram_not_in_flash.cmake: ELF_FILE and NM must both be set")
endif()

execute_process(
    COMMAND ${NM} ${ELF_FILE}
    OUTPUT_VARIABLE elf_nm_output
    RESULT_VARIABLE elf_nm_result
)
if(NOT elf_nm_result EQUAL 0)
    message(FATAL_ERROR "check_psram_not_in_flash.cmake: nm on ${ELF_FILE} failed")
endif()

string(REPLACE "\n" ";" elf_nm_lines "${elf_nm_output}")

set(checked_count 0)
set(flash_offenders "")
foreach(line IN LISTS elf_nm_lines)
    if(line MATCHES "^([0-9a-fA-F]+) +[A-Za-z] +(pl_psram_rt_[A-Za-z0-9_]+)$")
        set(sym_addr "${CMAKE_MATCH_1}")
        set(sym_name "${CMAKE_MATCH_2}")
        math(EXPR checked_count "${checked_count} + 1")
        # RP2350 XIP flash starts at 0x10000000; SRAM at 0x20000000. A
        # resolved link address beginning "10" is flash.
        string(SUBSTRING "${sym_addr}" 0 2 addr_prefix)
        if(addr_prefix STREQUAL "10")
            list(APPEND flash_offenders "${sym_name}@0x${sym_addr}")
        endif()
    endif()
endforeach()

if(checked_count EQUAL 0)
    message(FATAL_ERROR
        "check_psram_not_in_flash.cmake: found zero pl_psram_rt_* symbols in "
        "${ELF_FILE} -- either psram.c's direct-mode functions were renamed "
        "away from the pl_psram_rt_ convention this check matches on, or the "
        "build dropped them (e.g. LTO/inlining removed standalone symbols "
        "for functions that must stay individually checkable -- keep them "
        "non-static and __not_in_flash_func). Either way this check can no "
        "longer verify anything, treated as a failure rather than a silent "
        "pass.")
endif()

list(LENGTH flash_offenders offender_count)
if(offender_count GREATER 0)
    string(REPLACE ";" ", " offenders_str "${flash_offenders}")
    message(FATAL_ERROR
        "check_psram_not_in_flash.cmake: ${offender_count} pl_psram_rt_* "
        "symbol(s) are resident in FLASH (0x10xxxxxx) in the final link: "
        "${offenders_str}. Every pl_psram_rt_* function runs with QMI direct "
        "mode on (XIP off) and must be marked __no_inline_not_in_flash_func "
        "-- see psram.c.")
else()
    message(STATUS
        "check_psram_not_in_flash.cmake: OK -- all ${checked_count} checked "
        "pl_psram_rt_* symbols resolved outside flash (0x10xxxxxx).")
endif()
