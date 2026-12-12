# cyw43439_bt_sco_fix - reusable library (see ../FIX.md).
#
# Consume it from a pico-sdk project, either vendored as a submodule:
#     add_subdirectory(path/to/cyw43439-btpatch/src)
#     target_link_libraries(your_target cyw43439_bt_sco_fix)
# or fetched at configure time:
#     include(FetchContent)
#     FetchContent_Declare(cyw43439_btpatch
#         GIT_REPOSITORY https://github.com/coroiu/cyw43439-btpatch.git
#         GIT_TAG v0.1.0)
#     FetchContent_MakeAvailable(cyw43439_btpatch)
#     target_link_libraries(your_target cyw43439_bt_sco_fix)
#
# This is a CMake INTERFACE library. cyw43439_bt_sco_fix.c is a portable core with no
# dependencies; cyw43439_bt_sco_fix_cyw43.c is the pico-sdk/cyw43 binding, and the
# pico_cyw43_driver dependency below makes cyw43_ll.h and the backplane symbols
# resolve automatically in the consumer - no extra wiring needed.

add_library(cyw43439_bt_sco_fix INTERFACE)

target_sources(cyw43439_bt_sco_fix INTERFACE
    ${CMAKE_CURRENT_LIST_DIR}/cyw43439_bt_sco_fix.c
    ${CMAKE_CURRENT_LIST_DIR}/cyw43439_bt_sco_fix_cyw43.c)

target_include_directories(cyw43439_bt_sco_fix INTERFACE ${CMAKE_CURRENT_LIST_DIR})

# Provides cyw43_ll.h and cyw43_ll_{read,write}_backplane_mem.
target_link_libraries(cyw43439_bt_sco_fix INTERFACE pico_cyw43_driver)
