# AOSP aptX and aptX HD encoders (Apache-2.0), see PROVENANCE.md. Sources
# match upstream's Android.bp srcs. Bead pico-link-2tc2.3.
foreach(pl_aptx_pair "pl_aptx_enc|encoder_for_aptx|aptXbtenc.c"
                     "pl_aptxhd_enc|encoder_for_aptxhd|aptXHDbtenc.c")
    string(REPLACE "|" ";" pl_aptx_pair "${pl_aptx_pair}")
    list(GET pl_aptx_pair 0 target)
    list(GET pl_aptx_pair 1 dir)
    list(GET pl_aptx_pair 2 api_src)
    add_library(${target} STATIC
        ${dir}/src/ProcessSubband.c
        ${dir}/src/QmfConv.c
        ${dir}/src/QuantiseDifference.c
        ${dir}/src/${api_src}
    )
    target_include_directories(${target} PUBLIC ${CMAKE_CURRENT_LIST_DIR}/${dir}/include)
    # The two directories reuse header names, so src/ must stay private.
    target_include_directories(${target} PRIVATE ${CMAKE_CURRENT_LIST_DIR}/${dir}/src)
    # Upstream's "static but used in inline function" warnings have no -W name
    # to disable, so silence this vendored target only.
    target_compile_options(${target} PRIVATE -w)
endforeach()
