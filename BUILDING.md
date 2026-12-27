# Building ZanUI

[Back to the README](README.md)

ZanUI uses Rust and `wgpu`. Use a recent stable Rust toolchain and a compatible graphics driver. The `zanui` binary uses [Yoru](https://github.com/metehan120/yoru) and lives in `src/yoru_frontend/`. It uses the revision pinned in `Cargo.lock`. The `zanui-backend` library lives in `zanui-backend/` and can build without a GUI framework.

```sh
cargo build --release --locked               # Desktop app
cargo test --workspace --locked              # Both packages
cargo test -p zanui-backend --locked          # Backend only
```

Cargo builds for `x86_64` use the `x86-64-v3` baseline by default. The resulting binary requires a CPU with the v3 instruction set, including AVX2, BMI2, and FMA. Other target architectures are unchanged by this setting. It runs on x86_64 Linux with GNU libc and on Windows. macOS remains a target without equivalent validation.

## App icon

**Linux:** After a release build, `linux/install.sh` installs ZanUI for your user in `~/.local/bin`, with its icon and an entry in the app menu. To install another binary, give its path: `linux/install.sh path/to/zanui`. Some desktops only show the icon once this entry is installed. `linux/uninstall.sh` removes all of it again, but keeps your library and settings.

**Windows:** The build puts `docs/icons/zanui.ico` in the `.exe`. This needs a resource compiler: `rc.exe` from the Windows SDK for MSVC builds, or `windres` from MinGW-w64 for GNU builds, including those made on Linux.

## Linux release archive

```sh
linux/bundle.sh
```

This makes a release build and packs it as `target/bundle/zanui-linux-x86-64.tar.gz`, with `install.sh`, `uninstall.sh`, the icons, the app menu entry and the licenses. Options are passed on to `cargo build`. At the end it shows the oldest glibc the build runs on. That's the glibc of the system it was built on, so the script builds on Ubuntu 22.04, in a container, to support more distributions. This needs [Podman](https://podman.io/). To build on your own system instead, use `linux/bundle.sh --local`.

## Allocator selection

The default build uses `jemalloc`, except on Windows, where it uses the system allocator. Compiling `jemalloc` needs a C compiler and `make`. To use another allocator, disable the default features and enable just one allocator:

```sh
cargo build --release --locked --no-default-features --features system-allocator
cargo build --release --locked --no-default-features --features rsmalloc
cargo build --release --locked --no-default-features --features mimalloc
cargo build --release --locked --no-default-features --features hardened-malloc
```

`rsmalloc` is an alpha release for x86-64 Linux GNU targets; other targets fall back to the system allocator. It requires Rust 1.96+ and working libc RSEQ registration (glibc 2.35+).

`mimalloc` uses its `secure` feature. The optional `hardened-malloc` build requires a 64-bit Linux/Android target, a C23-capable compiler, an archiver, and compatible target libc headers. It reserves substantial virtual address space and can require a higher Linux `vm.max_map_count` on restrictive systems. Use the system allocator on unsupported targets. Do not pass `--all-features`: selecting more than one allocator is a compile-time error.

## Performance builds

```sh
cargo build --profile perf_test --offline --locked
cargo test --profile perf_test --offline --locked allocator::tests
```

`--offline` requires the locked dependencies to be cached. For what the startup log measures, see [Appearance, language, and diagnostics](FEATURES.md#appearance-language-and-diagnostics).
