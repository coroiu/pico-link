# Bead pico-link-g40i.4 (design .planning/design/2026-12-14-bootsel-button.md
# sec 1): pl_bootsel_read_xip_off runs while flash chip-select is floated, so
# it must be in SRAM and self-contained. Fails the build if the symbol is
# missing or in flash (0x10xxxxxx), calls anything, or holds a flash address
# in its literal pool.
#
# Inputs: ELF_FILE, NM, OBJDUMP.
if(NOT DEFINED ELF_FILE OR NOT DEFINED NM OR NOT DEFINED OBJDUMP)
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ELF_FILE, NM and OBJDUMP must all be set")
endif()

set(sym pl_bootsel_read_xip_off)
execute_process(COMMAND ${NM} ${ELF_FILE} OUTPUT_VARIABLE nm_out RESULT_VARIABLE rc)
if(NOT rc EQUAL 0)
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: nm on ${ELF_FILE} failed")
endif()
if(NOT nm_out MATCHES "([0-9a-fA-F]+) [A-Za-z] ${sym}\n")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ${sym} not found in ${ELF_FILE}; nothing was verified")
endif()
set(addr "${CMAKE_MATCH_1}")
if(addr MATCHES "^10")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ${sym} is in FLASH at 0x${addr}")
endif()

execute_process(COMMAND ${OBJDUMP} -d --disassemble=${sym} ${ELF_FILE} OUTPUT_VARIABLE dis RESULT_VARIABLE rc)
if(NOT rc EQUAL 0 OR NOT dis MATCHES "<${sym}>:")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: could not disassemble ${sym}")
endif()
if(dis MATCHES "\tblx?(\\.[nw])?\t")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ${sym} calls another function:\n${dis}")
endif()
# A branch to anything but itself (a tail call has no "bl").
string(REGEX REPLACE "<${sym}(\\+0x[0-9a-f]+)?>:?" "" others "${dis}")
if(others MATCHES "<[^\n>]+>")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ${sym} branches elsewhere:\n${dis}")
endif()
if(dis MATCHES "\\.word\t0x10[0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]")
    message(FATAL_ERROR "check_bootsel_not_in_flash.cmake: ${sym} refers to a flash address:\n${dis}")
endif()
message(STATUS "check_bootsel_not_in_flash.cmake: OK -- ${sym} at 0x${addr}, no calls, no flash references")
