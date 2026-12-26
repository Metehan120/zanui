# Why Yoru, and how fast is it in ZanUI?

[Yoru](https://github.com/metehan120/yoru) is a general-purpose GUI framework. ZanUI is one app that uses it, and its poster grids, scrolling detail pages, and image-heavy manga reader give me real workloads to test it on. I develop both projects, so this isn't an independent comparison.

## Why it fits

- **Keep the UI around.** Yoru retains mutable widgets. ZanUI can update an existing node or its scroll offset directly, without rebuilding a declarative tree or running a reconciliation pass. A screen can still be rebuilt when navigation or its content calls for it. This fits an app where a lot of interaction is moving through content that's already there.
- **Only load the artwork that's needed.** The Yoru frontend uses scroll position to decide when to request artwork. It checks ZanUI's existing disk cache before downloading. Its 96 MiB resident artwork payload budget evicts loaded images, not disk cache entries. That's a payload budget, not a cap on process memory or GPU atlas allocation.
- **Read geometry after layout.** Yoru [`b23de9c`](https://github.com/metehan120/yoru/commit/b23de9cea163868dd250b7aa86f683139644b761) added `on_layout` hooks. ZanUI uses them to check artwork visibility without requesting a follow-up frame just to read geometry, and to replace timer-based waits for layout. Hooks run only when the tree is laid out; edits from a layout hook are picked up on the next frame. Async completions still use draw hooks so they can be handled even when layout would be reused.
- **Don't fork the app's data.** Both frontends share the backend, local profile, settings, library, and reader state. I can iterate on the GUI without migrating my library or reimplementing storage. Yoru is now the default; legacy egui remains opt-in. The frontends still [differ in feature coverage](../FEATURES.md#frontend-differences).

## Profiled: scrolling the Discover poster grid

I scrolled Discover with hundreds of poster textures using Yoru [`9d8e220`](https://github.com/metehan120/yoru/commit/9d8e2200fc59b67854c6ee87f4cd07395e5c9974) and the `NO_BLOCKING` preset, which requests Mailbox presentation. Yoru's built-in profiler recorded 59,977 preparation passes. Layout ran on 59,808 of them (99.7%), so these aren't primarily idle frames.

| Stage | Mean elapsed time | Slowest 1% mean | Max |
| --- | ---: | ---: | ---: |
| UI preparation (profiler `frame`) | 66 µs | 166 µs | 5.698 ms |
| ↳ Layout | 50 µs | 114 µs | 0.727 ms |
| Acquire | 62 µs | 596 µs | 9.762 ms |
| Upload | 73 µs | 221 µs | 10.292 ms |
| ↳ Text upload | 60 µs | 198 µs | 10.175 ms |
| ↳ Image upload | 3 µs | 9 µs | 0.119 ms |
| Encode | 4 µs | 11 µs | 0.120 ms |
| Submit | 89 µs | 183 µs | 1.358 ms |
| Present | 41 µs | 86 µs | 1.009 ms |

The top-level averages add up to **about 335 µs per frame**. The profiler's `frame` row stops after UI preparation; it doesn't include acquiring or presenting the surface or submitting GPU work. Layout and the upload breakdown are already included in their parent rows. Newer Yoru revisions also report `layout hooks` under `frame`, separate from `layout`. The captures here predate that change. Each stage reports only the frames that reached it, so the sum is approximate and the slowest-1% values shouldn't be added together.

The image-upload timer stayed low during this scroll. It measures uploads, not the GPU's cost to draw or sample the posters. An earlier `NO_BLOCKING` run without LTO came in at about 406 µs across the measured stages, with 105 µs in preparation. These captures aren't a controlled LTO comparison, a GPU timing, or an FPS measurement. They also aren't directly comparable to the CPU-clock measurements below.

## Measured: scrolling Home

I ran two 12-second trials per frontend, with the order reversed on the second pair. Both used optimized `perf_test` builds (no LTO), Vulkan through XWayland, a 1280 × 700 window, and isolated profiles seeded from the same catalog and artwork cache. Yoru was pinned to [`9d8e220`](https://github.com/metehan120/yoru/commit/9d8e2200fc59b67854c6ee87f4cd07395e5c9974).

| Metric | Yoru | egui |
| --- | ---: | ---: |
| Observed Vulkan present mode | `MAILBOX` | `MAILBOX` |
| Mean whole-process CPU time per present | 0.324–0.354 ms | 0.868–0.875 ms |
| Whole-process CPU time, slowest 1% mean | 0.525–0.576 ms | 1.366–1.405 ms |
| Mean presenting-thread CPU time per present | 0.297–0.323 ms | 0.823–0.830 ms |
| Presenting-thread CPU time, slowest 1% mean | 0.491–0.511 ms | 1.197–1.217 ms |
| Presents issued in 12 seconds | 6,742–17,623 | 4,630–4,633 |

Yoru used **about 59–63% less process CPU time per present**. Both Yoru trials are included; the reason for the difference in present counts wasn't isolated. In Mailbox mode, a newer present can replace one that hasn't been displayed yet.

The Vulkan probe sampled process and presenting-thread CPU clocks at `vkQueuePresentKHR` in both apps. These are CPU-clock deltas between calls, not elapsed frame times. The slowest 1% is the mean of the highest 1% of those deltas, not the 99th percentile or the maximum. Present calls do not count frames displayed by the monitor.

### What this doesn't prove

These runs measure **ZanUI's two Home implementations**, not two frameworks rendering identical UI frame for frame. Layout, redraw behavior, and feature coverage differ. Because the new run also changed the input, Yoru revision, and presentation mode, it doesn't isolate a change from the earlier run. Neither comparison measures idle CPU, GPU time, end-to-end input latency, or manga reader performance.
