# ZanUI

**Find your next anime or manga. Keep your place. Read without leaving the app.**

ZanUI is a desktop app for discovery, local library tracking, and manga reading. Use it without an account, or connect AniList when you want to sync your lists.

ZanUI uses a **native desktop UI** built in Rust with `egui` and rendered through `wgpu`. It doesn’t embed a WebView or bundle a browser engine.

[Build and run](#build-and-run) · [Highlights](#highlights) · [All features](FEATURES.md) · [Provider plugin guide](PROVIDERS.md)

## Build and run

From the repository root, with a recent stable Rust toolchain and a graphics driver compatible with `wgpu`:

```sh
cargo build --release --locked
cargo run --release --locked
```

- **CPU:** `x86_64` builds require an **x86-64-v3** CPU, including AVX2, BMI2, and FMA. Other architectures don’t use that baseline.
- **Network:** AniList browsing and online manga need a connection. Local tracking and reading don’t require sign-in.
- **PDF support:** Install Poppler and make sure `pdfinfo` and `pdftoppm` are on `PATH`.

[Build and allocator options](BUILDING.md)

| Home · Light theme | Home · Dark theme |
| :---: | :---: |
| ![ZanUI Home with a spotlight and trending titles in the light theme](docs/screenshots/home.webp) | ![The same Home view in the dark theme](docs/screenshots/home-dark.webp) |

*ZanUI running on COSMIC. Catalog data and artwork are provided by AniList.*

To slide between themes for Home, Quick Switcher, and Title Details, open [`docs/theme-comparison.html`](docs/theme-comparison.html) in a browser from a local clone. GitHub displays the static pairs.

## Highlights

### Jump there with the Quick Switcher

Press `Ctrl+K` (`⌘K` on macOS) to open a page, find a library title, or jump to a section like **Airing Calendar**, **Up Next**, or **Manga Providers**. Leave the query empty to revisit your three most recent distinct titles from the current session. Jumps within a page don’t add a Back step.

| Light theme | Dark theme |
| :---: | :---: |
| ![Quick Switcher over Discover in the light theme](docs/screenshots/quick-switcher.webp) | ![Quick Switcher over Discover in the dark theme](docs/screenshots/quick-switcher-dark.webp) |


### Discover something worth starting

Browse trending, popular, and upcoming anime or manga; explore casts and studios; or save the filters you use often. The **Airing Calendar** can show your library or AniList’s public schedule, and recommendations use genres from your watch history to surface anime you haven’t added.

| Title Details · Light theme | Title Details · Dark theme |
| :---: | :---: |
| ![Wide One Piece title details in the light theme](docs/screenshots/title-details.webp) | ![The same wide One Piece title details in the dark theme](docs/screenshots/title-details-dark.webp) |

### Keep a library that works without an account

Track episodes, chapters, volumes, scores, and notes. Organize titles into custom lists and pick up from **Up Next**. Connect AniList later if you want sync, keep selected entries local, or export a checksummed JSON backup without signing in.

### Read in the same app

Link image folders, CBZ/ZIP archives, or PDFs to chapters and resume at the page you left off. Read one page at a time or use a continuous **Webtoon** layout. Online reading uses the same reader with provider plugins you install and approve.

### Make it yours

Follow your system theme, choose light or dark, or build a custom palette. Change the interface scale, reduce motion, rebind shortcuts, and switch between English, Türkçe, and 日本語 without restarting.


[See the full feature list, shortcuts, and limits →](FEATURES.md)

## Philosophy

- **Local first, connected by choice.** The library and local reader don’t depend on an account. Discovery uses AniList; syncing is optional.
- **Fewer steps, not fewer choices.** Quick Switcher, saved filters, and Up Next save clicks without hiding the regular pages or controls.
- **Stay useful while loading.** Keep available cached results visible during a refresh instead of replacing them with an empty page when a request fails.
- **Keep the user in control.** Approve providers before using them, choose what syncs, and unlink local chapters without deleting the source files.


## How it was built

I directed the frontend’s look, feel, and features, and used AI to assist with implementation. I wrote the original backend core myself and later audited the backend.
