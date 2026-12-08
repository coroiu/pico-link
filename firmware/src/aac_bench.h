// Pico Link firmware -- on-target AAC-LC encoder benchmark (bead
// pico-link-2tc2.12). Built only with -DPL_DIAG_AAC_BENCH=ON; see
// firmware/cmake/aac_bench.cmake. The encoder (Fedora's fdk-aac-free) is not
// part of this repository.
#ifndef PL_AAC_BENCH_H
#define PL_AAC_BENCH_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Runs the benchmark on core1 and resets core1 afterwards. Call at boot,
// before pl_ui_create() and pl_a2dp_launch_core1(). `scratch` is borrowed for
// the bench's core1 stack and buffers and may be reused after return, so the
// bench build keeps the plain build's free heap.
void pl_aac_bench_run(void *scratch, size_t scratch_bytes);

// Logs the stored results, rate-limited to once per 5 s. Call from the main
// loop: boot-time output is lost because no console reader is attached yet.
void pl_aac_bench_report(void);

// Records the sink's AAC SEP capability for the report.
void pl_aac_bench_note_sink_cap(uint8_t object_types, uint16_t sampling_frequencies, uint8_t channels,
                                uint32_t bit_rate, uint8_t vbr);

#ifdef __cplusplus
}
#endif

#endif // PL_AAC_BENCH_H
