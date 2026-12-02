# Building ZanUI

[Back to the README](README.md)

ZanUI uses Rust, `eframe`/`egui`, and `wgpu`. Use a recent stable Rust toolchain and a graphics driver compatible with `wgpu` for the desktop app. The root `zanui` package contains the GUI in `src/frontend`; the `zanui-backend` library lives in `crates/zanui-backend` and can build without `eframe` or `wgpu`.

```sh
cargo build --release --locked               # Desktop app
cargo test --workspace --locked              # Both packages
cargo test -p zanui-backend --locked          # Backend only
```

Cargo builds for `x86_64` use the `x86-64-v3` baseline by default. The resulting binary requires a CPU with the v3 instruction set, including AVX2, BMI2, and FMA. Other target architectures are unchanged by this setting. The project’s native builds have been validated on x86_64 Linux with GNU libc; do not assume equivalent validation on other platforms.

## Allocator selection

The default build uses Rust’s system allocator. The following explicit choices are mutually exclusive:

```sh
cargo build --release --locked --features system-allocator
cargo build --release --locked --features mimalloc
cargo build --release --locked --features hardened-malloc
```

`mimalloc` uses its `secure` feature. The optional `hardened-malloc` build requires a 64-bit Linux/Android target, a C23-capable compiler, an archiver, and compatible target libc headers. It reserves substantial virtual address space and can require a higher Linux `vm.max_map_count` on restrictive systems. Use the system allocator on unsupported targets. Do not pass `--all-features`: selecting more than one allocator is a compile-time error.

## Performance builds

```sh
cargo build --profile perf_test --offline --locked
cargo test --profile perf_test --offline --locked allocator::tests
```

`--offline` requires the locked dependencies to be cached. For what the startup log measures, see [Appearance, language, and diagnostics](FEATURES.md#appearance-language-and-diagnostics).
