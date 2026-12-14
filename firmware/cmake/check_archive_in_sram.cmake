# Bead pico-link-2tc2.3: fail the build if an archive still has a non-empty
# .text* or .rodata* section after the .time_critical rename, i.e. something
# would be placed in flash (e.g. -ffunction-sections or a .rodata.cst4).
# Inputs: ARCHIVE, OBJDUMP.
if(NOT DEFINED ARCHIVE OR NOT DEFINED OBJDUMP)
    message(FATAL_ERROR "check_archive_in_sram.cmake: ARCHIVE and OBJDUMP must be set")
endif()

execute_process(COMMAND ${OBJDUMP} -h ${ARCHIVE} OUTPUT_VARIABLE out RESULT_VARIABLE res)
if(NOT res EQUAL 0)
    message(FATAL_ERROR "check_archive_in_sram.cmake: objdump on ${ARCHIVE} failed")
endif()
if(NOT out MATCHES "\\.time_critical")
    message(FATAL_ERROR "check_archive_in_sram.cmake: no .time_critical section in ${ARCHIVE}")
endif()

string(REPLACE "\n" ";" lines "${out}")
set(offenders "")
foreach(line IN LISTS lines)
    if(line MATCHES "^ *[0-9]+ +(\\.(text|rodata)[^ ]*) +([0-9a-fA-F]+)")
        set(name "${CMAKE_MATCH_1}")
        if(NOT CMAKE_MATCH_3 MATCHES "^0+$")
            list(APPEND offenders "${name}")
        endif()
    endif()
endforeach()
if(offenders)
    message(FATAL_ERROR "check_archive_in_sram.cmake: flash-resident sections in ${ARCHIVE}: ${offenders}")
endif()
