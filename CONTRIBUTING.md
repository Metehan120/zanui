# Contributing to ZanUI

ZanUI is a personal hobby project. Bug reports, documentation fixes, translations, and focused patches are welcome. Open an issue before starting a large feature or refactor so we can discuss whether it fits the project. Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md).

## Report a bug

For a security problem, don't open an issue. Follow the [security policy](SECURITY.md) instead.

Check for an existing issue first. Include the ZanUI version or commit, your OS and desktop environment, steps to reproduce, and what you expected versus what happened. Screenshots or short log excerpts help when relevant. Remove account tokens, personal paths, and other private information before posting.

## Make a change

- The desktop UI lives in `src/yoru_frontend/`; shared application logic and persistence live in `zanui-backend/`. Keep a fix in the layer that owns the behavior.
- Keep pull requests focused. Avoid unrelated formatting or dependency updates, and add a regression test when practical.
- When adding UI text, update all three packs in `languages/` and preserve format placeholders. For manga provider work, see [the provider guide](PROVIDERS.md). Use sample content you have permission to share.
- For UI changes, include screenshots or a short description of what you checked. For performance claims, include the workload and before/after measurements.

## License

By contributing, you agree that your changes are licensed under the [GNU General Public License](LICENSE), version 3 or later, like the rest of ZanUI.

## Check your work

From the repository root, with a recent stable Rust toolchain:

```sh
cargo fmt --all -- --check
cargo test --workspace --locked --no-fail-fast
```

For backend-only changes, start with `cargo test -p zanui-backend --locked`. See [BUILDING.md](BUILDING.md) for platform and allocator notes. In your pull request, explain what changed, why, and which checks you ran. Note any existing failures separately rather than folding unrelated fixes into the patch.
