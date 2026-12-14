# Root entry point so FetchContent_MakeAvailable() / add_subdirectory() of the repo root works.
# Defines the library targets from src/ (use cyw43439_bt_sco). The firmware/ harness is a separate project.
cmake_minimum_required(VERSION 3.13)
if (NOT CMAKE_PROJECT_NAME)
    project(cyw43439_btpatch C ASM)
endif()
add_subdirectory(${CMAKE_CURRENT_LIST_DIR}/src)
