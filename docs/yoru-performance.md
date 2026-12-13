# Why Yoru, and how fast is it in ZanUI?

[Yoru](https://github.com/metehan120/yoru) is a general-purpose GUI framework. ZanUI is one app that uses it, and its poster grids, scrolling detail pages, and image-heavy manga reader give me real workloads to test it on. I develop both projects, so this isn't an independent comparison.

## Why it fits

- **Keep the UI around.** Yoru retains mutable widgets. ZanUI can update an existing node or its scroll offset directly, without rebuilding a declarative tree or running a reconciliation pass. A screen can still be rebuilt when navigation or its content calls for it. This fits an app where a lot of interaction is moving through content that's already there.
- **Only load the artwork that's needed.** The Yoru frontend uses scroll position to decide when to request artwork. It checks ZanUI's existing disk cache before downloading. Its 96 MiB resident artwork payload budget evicts loaded images, not disk cache entries. That's a payload budget, not a cap on process memory or GPU atlas allocation.
- **Don't fork the app's data.** Both frontends share the backend, local profile, settings, library, and reader state. I can iterate on the GUI without migrating my library or reimplementing storage. egui is still the default and has [more complete feature coverage](../FEATURES.md#optional-yoru-frontend).

## Measured: scrolling Home

On one Linux desktop, I ran each frontend twice for 12 seconds with the same scripted wheel input (40 down, 40 up, repeated at 120 wheel steps per second). Both started on Home after onboarding, used isolated profiles seeded from the same catalog and artwork cache, and got a warm-up scroll before measurement. Both used optimized `perf_test` builds, a 1280 × 700 window, and Vulkan `FIFO_RELAXED` presentation through XWayland. Yoru was pinned to [`2b4921e`](https://github.com/metehan120/yoru/commit/2b4921eb09c64811aed3859d3ee1a0e829a5df95).

| Metric | Yoru | egui |
| --- | ---: | ---: |
| Mean whole-process CPU time per present | 0.364–0.372 ms | 0.974–0.990 ms |
| Whole-process CPU time, slowest 1% mean | 1.155–1.202 ms | 1.448–2.502 ms |
| Presenting-thread CPU time, slowest 1% mean | 1.063–1.122 ms | 1.105–1.154 ms |
| CPU use during the scroll, as a share of one logical core | 9.26–9.46% | 35.06–35.65% |
| Presents issued in 12 seconds | 3,021–3,024 | 4,320–4,322 |

The headline is **about 74% less process CPU time over the same scroll input**. Yoru spent less CPU time per present and issued fewer presents. The presenting-thread slowest 1% was much closer: the two ranges overlap.

The same external probe sampled process and presenting-thread CPU clocks at `vkQueuePresentKHR` in both apps. The per-present figures are CPU-clock deltas between calls, not elapsed frame times. The slowest 1% is the mean of the highest 1% of those deltas within each run, not the maximum or the 99th percentile. Present calls are not a count of frames displayed by the monitor.

### What this doesn't prove

This measures **ZanUI's two Home implementations**, not two frameworks rendering identical UI frame for frame. Their layout, redraw behavior, and feature coverage differ. It doesn't isolate how much of the difference comes from retention, culling, or anything else. It also doesn't measure idle CPU, GPU time, end-to-end input latency, or manga reader performance. These numbers are a reason to keep investing in Yoru for ZanUI, not a blanket claim that retained mode beats egui.
