# Bead pico-link-f1rf.8: report (WARNING, not fatal) when the nominal main
# stack range [__StackBottom, __StackTop) overlaps .bss (__bss_end__). The SDK
# linker ASSERT does not catch it. Today pico_link_hw overlaps; f1rf.3 sizes
# stack vs heap, so this must not fail the build yet -- flip to FATAL_ERROR then.
# Inputs: ELF_FILE, NM.
if(NOT DEFINED ELF_FILE OR NOT DEFINED NM)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: ELF_FILE and NM must both be set")
endif()
execute_process(COMMAND ${NM} ${ELF_FILE} OUTPUT_VARIABLE out RESULT_VARIABLE rc)
if(NOT rc EQUAL 0)
    message(FATAL_ERROR "check_stack_bss_overlap.cmake: nm failed")
endif()
foreach(sym __StackBottom __StackTop __bss_end__)
    if(out MATCHES "([0-9a-fA-F]+) +[A-Za-z] +${sym}\n")
        math(EXPR ${sym} "0x${CMAKE_MATCH_1}")
    else()
        message(FATAL_ERROR "check_stack_bss_overlap.cmake: symbol ${sym} not found")
    endif()
endforeach()
if(__bss_end__ GREATER __StackBottom)
    math(EXPR usable "${__StackTop} - ${__bss_end__}")
    message(WARNING "check_stack_bss_overlap.cmake: main stack range overlaps .bss; only ${usable} bytes usable above __bss_end__ (bead f1rf.3)")
else()
    message(STATUS "check_stack_bss_overlap.cmake: OK -- stack does not overlap .bss")
endif()
