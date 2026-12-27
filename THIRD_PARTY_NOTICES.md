# Third-party notices

ZanUI's own code is licensed under the [GNU General Public License](LICENSE), version 3 or later, except for the demo provider, which is under the [MIT License](docs/licenses/provider-demo-MIT.txt). Third-party code, data, and fonts retain their own licenses. The notices below cover bundled assets and selected dependencies from the locked `x86_64-unknown-linux-gnu` build; they are not an exhaustive inventory of every dependency or target.

## Bundled fonts

- **ZanUI Fallback** — Adobe, SIL Open Font License 1.1. See the [copyright notice and license](font/ZanUIFallback-OFL.txt).
- **Yoru icons** (bundled with Yoru) — a subset of Lucide 1.96.0, ISC and MIT. See the [notices](docs/licenses/lucide-icons.txt).

## Selected dependencies

- **`option-ext` 0.2.0** — [Mozilla Public License 2.0](docs/licenses/option-ext-MPL-2.0.txt). The corresponding source for the unmodified crate is available from [crates.io (`option-ext` 0.2.0)](https://crates.io/api/v1/crates/option-ext/0.2.0/download).
- **`self_cell` 1.3.0** — offered under Apache-2.0 or GPL-2.0-only; ZanUI uses the [Apache-2.0 option](docs/licenses/self_cell-Apache-2.0.txt).
- **`webpki-roots` 1.0.12** — [Community Data License Agreement – Permissive 2.0](docs/licenses/webpki-roots-CDLA-Permissive-2.0.txt).
- **Interface:** [`yoru`](https://github.com/metehan120/yoru) — [MIT License](https://github.com/metehan120/yoru/blob/d66faeb7ad6dd046230fdd8eac1735e25d95bcb5/LICENSE).
- **Allocators:** Default builds, except on Windows, include [jemalloc](docs/licenses/jemalloc-upstream-BSD-2-Clause.txt) under BSD-2-Clause and its [bindings](docs/licenses/jemalloc-bindings-MIT.txt), used under MIT. Builds with `rsmalloc` include [RSMalloc](docs/licenses/rsmalloc-MIT.txt) under MIT. Builds with `mimalloc` include the [bindings](docs/licenses/mimalloc-bindings-MIT.txt) and [upstream allocator](docs/licenses/mimalloc-upstream-MIT.txt), both under MIT. Builds with `hardened-malloc` include [GrapheneOS hardened_malloc](docs/licenses/hardened-malloc-GrapheneOS-MIT.txt), also under MIT.

## Packaging a binary release

Say where to get the source code of the exact version you ship, as the GPL requires. Include ZanUI’s `LICENSE`, this file, and the license texts referenced here. Also include the applicable copyright, license, and upstream `NOTICE` files for the rest of the dependencies actually shipped in your build. Use `Cargo.lock` and `cargo metadata --locked --filter-platform <target>` with the features used for the release to check Rust dependencies; check bundled native libraries and assets separately. Keep the relative paths above intact, or update them in the packaged copy.
