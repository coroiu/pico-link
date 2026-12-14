// Pico Link firmware -- on-target aptX / aptX HD encoder benchmark (bead
// pico-link-2tc2.4, design .planning/design/2026-12-08-more-codecs.md sec 3
// step 3). Built only with -DPL_DIAG_APTX_BENCH=ON.
#ifndef PL_APTX_BENCH_H
#define PL_APTX_BENCH_H

// Runs the benchmark on core1 and resets core1 afterwards. Call at boot,
// before pl_a2dp_launch_core1().
void pl_aptx_bench_run(void);

// Logs the stored results, rate-limited to once per 5 s. Call from the main
// loop: boot-time output is lost because no console reader is attached yet.
void pl_aptx_bench_report(void);

#endif // PL_APTX_BENCH_H
