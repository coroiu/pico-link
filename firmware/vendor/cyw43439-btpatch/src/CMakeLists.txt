# cyw43439_bt_sco_fix - reusable library (see ../FIX.md).
#
# Add to a project with:   add_subdirectory(path/to/cyw43439-btpatch/src)
# then link:               target_link_libraries(your_target cyw43439_bt_sco_fix)
#
# The portable core (cyw43439_bt_sco_fix.c) has no dependencies. The optional
# pico-sdk/cyw43 binding (cyw43439_bt_sco_fix_cyw43.c) needs cyw43_ll.h and the
# cyw43 driver; enable it with -DCYW43439_BT_SCO_FIX_CYW43=ON and make sure the
# cyw43 driver's headers/library are linked into your target.

# EXCLUDE_FROM_ALL: only built if you link it explicitly. It is NOT needed with the INTERFACE target below, and
# CYW43439_BT_SCO_FIX_CYW43 must stay OFF when you use cyw43439_bt_sco (the binding is already part of that target).
add_library(cyw43439_bt_sco_fix STATIC EXCLUDE_FROM_ALL
    cyw43439_bt_sco_fix.c
    cyw43439_bt_sco_hci.c
)
target_include_directories(cyw43439_bt_sco_fix PUBLIC ${CMAKE_CURRENT_LIST_DIR})

option(CYW43439_BT_SCO_FIX_CYW43 "Build the pico-sdk/cyw43 backplane binding" OFF)
if (CYW43439_BT_SCO_FIX_CYW43)
    target_sources(cyw43439_bt_sco_fix PRIVATE cyw43439_bt_sco_fix_cyw43.c)
    # The binding #includes cyw43_ll.h and calls cyw43_ll_{read,write}_backplane_reg.
    # Link your project's cyw43 driver target so those headers/symbols resolve,
    # e.g.: target_link_libraries(cyw43439_bt_sco_fix PUBLIC pico_cyw43_arch_none)
    # (target name depends on your pico_cyw43_arch flavour).
endif()

# ---- Preferred for pico-sdk projects: an INTERFACE target --------------------------------------------------
# Compiles the portable core, the SCO-over-HCI hooks and the cyw43 binding *inside the consuming target*, so
# cyw43_ll.h / cyw43 include paths resolve from the consumer's own pico_cyw43_* link (no STATIC-library include
# problem, no per-file copying):
#     add_subdirectory(path/to/cyw43439-btpatch/src)
#     target_link_libraries(your_target PRIVATE pico_cyw43_arch_threadsafe_background cyw43439_bt_sco)
add_library(cyw43439_bt_sco INTERFACE)
target_sources(cyw43439_bt_sco INTERFACE
    ${CMAKE_CURRENT_LIST_DIR}/cyw43439_bt_sco_fix.c
    ${CMAKE_CURRENT_LIST_DIR}/cyw43439_bt_sco_hci.c
    ${CMAKE_CURRENT_LIST_DIR}/cyw43439_bt_sco_fix_cyw43.c
)
target_include_directories(cyw43439_bt_sco INTERFACE ${CMAKE_CURRENT_LIST_DIR})
if (TARGET pico_cyw43_driver)
    target_link_libraries(cyw43439_bt_sco INTERFACE pico_cyw43_driver)   # cyw43_ll.h
endif()
