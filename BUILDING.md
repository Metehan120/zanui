# Building ZanUI

[Back to the README](README.md)

ZanUI uses Rust and `wgpu`. Use a recent stable Rust toolchain and a compatible graphics driver. The `zanui` binary uses [Yoru](https://github.com/metehan120/yoru) and lives in `src/yoru_frontend/`. It uses the revision pinned in `Cargo.lock`. The `zanui-backend` library lives in `zanui-backend/` and can build without a GUI framework.

```sh
cargo build --release --locked               # Desktop app
cargo test --workspace --locked              # Both packages
cargo test -p zanui-backend --locked          # Backend only
```

Cargo builds for `x86_64` use the `x86-64-v3` baseline by default. The resulting binary requires a CPU with the v3 instruction set, including AVX2, BMI2, and FMA. Other target architectures are unchanged by this setting. It runs on x86_64 Linux with GNU libc and on Windows. macOS remains a target without equivalent validation.

## Allocator selection

The default build uses `rsmalloc` on x86-64 Linux GNU targets and the system allocator elsewhere. RSMalloc is an alpha release and requires Rust 1.96+ and working libc RSEQ registration (glibc 2.35+). If your environment does not provide RSEQ, or you prefer another allocator, disable the default features and explicitly enable Yoru with just one allocator:

```sh
cargo build --release --locked --no-default-features --features yoru,system-allocator
cargo build --release --locked --no-default-features --features yoru,mimalloc
cargo build --release --locked --no-default-features --features yoru,hardened-malloc
```

`mimalloc` uses its `secure` feature. The optional `hardened-malloc` build requires a 64-bit Linux/Android target, a C23-capable compiler, an archiver, and compatible target libc headers. It reserves substantial virtual address space and can require a higher Linux `vm.max_map_count` on restrictive systems. Use the system allocator on unsupported targets. Do not pass `--all-features`: selecting more than one allocator is a compile-time error.

## Performance builds

```sh
cargo build --profile perf_test --offline --locked
cargo test --profile perf_test --offline --locked allocator::tests
```

`--offline` requires the locked dependencies to be cached. For what the startup log measures, see [Appearance, language, and diagnostics](FEATURES.md#appearance-language-and-diagnostics).
