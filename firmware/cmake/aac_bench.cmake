# AAC-LC encoder benchmark (bead pico-link-2tc2.12), included only when
# PL_DIAG_AAC_BENCH=ON. Never part of a release or CI build, and nothing of the
# encoder is committed to this repository.
#
# The encoder is Fedora's LC-only fdk-aac-free 2.0.3 (licence: FDK-AAC, see the
# tarball's NOTICE and .research/findings/2026-12-08-aac-licensing.md). Fetch it
# into a directory outside the repository and point PL_FDK_AAC_DIR at it:
#
#   curl -fLO https://wtaymans.fedorapeople.org/fdk-aac-free-2.0.3.tar.gz
#   shasum -a 512 fdk-aac-free-2.0.3.tar.gz   # must match Fedora's `sources`:
#     d5dcb11d95acd3671fe0d92f5a4954b3f25faf0937d7f94a02bec9d7e556b321
#     f4e3205b91fe40b3475f04ee9f879609c6419a6c699f5d854658c9a6f8b524f1
#   tar -xzf fdk-aac-free-2.0.3.tar.gz
#   cmake ... -DPL_DEBUG_REMOTE=ON -DPL_DIAG_AAC_BENCH=ON \
#             -DPL_FDK_AAC_DIR=/path/to/fdk-aac-2.0.3
#
# Do not use upstream FDK: it carries the SBR/PS/MPEG Surround code.

if(DEFINED ENV{CI} OR NOT PL_FW_VERSION_STRING STREQUAL "dev")
    message(FATAL_ERROR "pico-link: PL_DIAG_AAC_BENCH is not allowed in CI or release builds")
endif()
if(NOT PL_DEBUG_REMOTE)
    message(FATAL_ERROR "pico-link: PL_DIAG_AAC_BENCH needs PL_DEBUG_REMOTE=ON (DSP bench program)")
endif()
if(NOT EXISTS "${PL_FDK_AAC_DIR}/README.fedora" OR NOT EXISTS "${PL_FDK_AAC_DIR}/NOTICE")
    message(FATAL_ERROR "pico-link: PL_FDK_AAC_DIR must be an extracted fdk-aac-free tree")
endif()
if(EXISTS "${PL_FDK_AAC_DIR}/libSBRenc" OR EXISTS "${PL_FDK_AAC_DIR}/libSACenc")
    message(FATAL_ERROR "pico-link: ${PL_FDK_AAC_DIR} contains SBR/SAC code; use the LC-only fdk-aac-free")
endif()

set(_pl_fdk_srcs "")
set(_pl_fdk_incs "")
foreach(_pl_fdk_mod libAACenc libFDK libSYS libMpegTPEnc libPCMutils)
    file(GLOB _pl_fdk_mod_srcs "${PL_FDK_AAC_DIR}/${_pl_fdk_mod}/src/*.cpp")
    list(APPEND _pl_fdk_srcs ${_pl_fdk_mod_srcs})
    list(APPEND _pl_fdk_incs "${PL_FDK_AAC_DIR}/${_pl_fdk_mod}/include")
endforeach()

add_library(pl_fdk_aac_enc STATIC ${_pl_fdk_srcs})
target_include_directories(pl_fdk_aac_enc PUBLIC ${_pl_fdk_incs})
# Third-party code: warnings off.
target_compile_options(pl_fdk_aac_enc PRIVATE -w -fno-exceptions -fno-rtti)

target_sources(pico_link PRIVATE src/aac_bench.c)
target_compile_definitions(pico_link PRIVATE PL_DIAG_AAC_BENCH=1)
target_link_libraries(pico_link pl_fdk_aac_enc)
