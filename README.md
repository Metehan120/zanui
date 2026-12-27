<h1><img src="docs/icons/zanui.svg" width="44" align="center" alt=""> ZanUI</h1>

**Find your next anime or manga. Keep your place. Read without leaving the app.**

[Website](https://zanuiapp.moe/) · [Download](https://github.com/Metehan120/zanui/releases/latest) · [All features](FEATURES.md) · [What’s new](UPDATES.md) · [Build it](#build-and-run) · [Write a provider](PROVIDERS.md)

**ZanUI is free and open source under the [GNU GPL](LICENSE), version 3 or later.** Versions 2.0 and earlier are [MIT](#license).

The current versions of the [terms of service](https://zanuiapp.moe/terms.html) and [privacy policy](https://zanuiapp.moe/privacy.html) apply to everyone who uses ZanUI.

> [!IMPORTANT]
> **ZanUI 2.1 and later will use the [GNU GPL](https://www.gnu.org/licenses/gpl-3.0.html), version 3 or later (GPL-3.0-or-later).** ZanUI 2.0 and earlier stay under the [MIT License](LICENSE).

The current versions of the [terms of service](https://zanuiapp.moe/terms.html) and [privacy policy](https://zanuiapp.moe/privacy.html) apply to everyone who uses ZanUI.

![ZanUI’s dark Home screen with the spotlight banner and trending titles](docs/screenshots/home-dark.webp)

ZanUI is a desktop app for discovering anime and manga, tracking your library, and reading manga. It works without an account, or you can connect AniList to sync your lists. It’s a personal hobby project, not a professional product.

## Download

Get ZanUI 2.1 from the [release page](https://github.com/Metehan120/zanui/releases/latest):

- **Windows:** open `zanui-windows-x86-64.exe`. It isn’t signed, so Windows may ask you to confirm.
- **Linux:** extract `zanui-linux-x86-64.tar.gz` and run `./zanui`, or run `./install.sh` to add it to your app menu. `./uninstall.sh` removes it again and keeps your library.

Both need a CPU with AVX2 and a graphics driver compatible with `wgpu`.

> [!WARNING]
> **ZanUI does not provide episodes or chapters.**
>
> It doesn’t host, stream, sell or distribute any anime or manga, and it comes with no sources or provider plugins. AniList supplies information and artwork only.
>
> What you read comes from your own files, or from plugins you find and install yourself. Those plugins aren’t part of ZanUI. You’re responsible for only using files and sources you have the right to access.

## Privacy

**ZanUI and Yoru don’t collect any information about you.** There’s no telemetry, analytics or crash reporting, and nothing is sent to me.

Your library, notes and settings stay on your computer, unless you choose to sync your lists with AniList. ZanUI connects to AniList for catalog data and artwork, to GitHub and zanuiapp.moe once a day to check for updates and policy changes (you can turn both off), and to the sites used by any provider plugins you install.

[Read the full privacy policy](https://zanuiapp.moe/privacy.html)

## Highlights

| Home · Light theme | Home · Dark theme |
| :---: | :---: |
| ![ZanUI Home with a spotlight and trending titles in the light theme](docs/screenshots/home.webp) | ![The same Home view in the dark theme](docs/screenshots/home-dark.webp) |

*ZanUI running on COSMIC. Catalog data and artwork are provided by AniList.*

[Drag between the light and dark themes on the website](https://zanuiapp.moe/themes.html)

### Jump there with the Quick Switcher

Press `Ctrl+K` (`⌘K` on macOS) to open a page, find a library title, or jump to a section like **Airing Calendar**, **Up Next**, or **Providers**. Leave the query empty to revisit your three most recent titles from this session, or press `Ctrl+Enter` (`⌘Enter`) to search the catalog directly.

| Light theme | Dark theme |
| :---: | :---: |
| ![Quick Switcher over Discover in the light theme](docs/screenshots/quick-switcher.webp) | ![Quick Switcher over Discover in the dark theme](docs/screenshots/quick-switcher-dark.webp) |

### Find titles even with a typo

**Fuzzy title matching** catches small typos in the Quick Switcher and library and offers corrections in the search box. Match available English, romaji, or native titles without changing your display language. Use `Tab` to accept a suggestion without submitting, or restore a previous search with its media type and filters intact.

### Discover something worth starting

Browse trending, popular, and upcoming anime or manga, explore casts and studios, or save the filters you use often. **Middle-click** a title card for a quick preview without leaving the page. The **Airing Calendar** can show your library or AniList’s public schedule, and recommendations use genres from your watch history to surface anime you haven’t added.

| Title Details · Light theme | Title Details · Dark theme |
| :---: | :---: |
| ![Wide One Piece title details in the light theme](docs/screenshots/title-details.webp) | ![The same wide One Piece title details in the dark theme](docs/screenshots/title-details-dark.webp) |

### Keep a library that works without an account

Track episodes, chapters, volumes, scores, and notes. Organize titles into custom lists and use **Up Next** to log an episode with one click (with Undo) or resume a local manga chapter. Connect AniList later if you want sync, keep selected entries local, or export a checksummed JSON backup without signing in.

### Read in the same app

Link image folders or CBZ/ZIP archives to chapters and resume at the page you left off. Read one page at a time or use a continuous **Webtoon** layout. Online reading uses the same reader with provider plugins you install and approve.

| Reader · Light theme | Reader · Dark theme |
| :---: | :---: |
| ![The manga reader with its side panel in the light theme, showing a made-up manga](docs/screenshots/reader.webp) | ![The same reader page in the dark theme](docs/screenshots/reader-dark.webp) |

### Make it yours

Follow your system theme, choose light or dark, or build a custom palette. Pick any accent color and installed font, reorder or hide Home sections, and shrink the sidebar to icons. Change the interface scale, reduce motion, rebind shortcuts, and switch between English, Türkçe, and 日本語 without restarting.

[See the full feature list, shortcuts, and limits →](FEATURES.md)

## Build and run

**IMPORTANT: [Read this legal warning](#download) first.**

From the repository root, with a recent stable Rust toolchain and a graphics driver compatible with `wgpu`:

```sh
cargo build --release --locked
cargo run --release --locked
```

- **CPU:** `x86_64` builds require an **x86-64-v3** CPU, including AVX2, BMI2, and FMA. Other architectures don’t use that baseline.
- **Network:** AniList browsing and online manga need a connection. Local tracking and reading don’t require sign-in.
- **One instance per profile:** If ZanUI is already running for the same local data directory, another launch shows a warning instead of opening the main interface.

[Build and allocator options](BUILDING.md)

## Under the hood

ZanUI runs on [Yoru](https://github.com/metehan120/yoru), a retained-mode GUI framework in Rust that started as part of this app. It draws through `wgpu`, without a WebView or bundled browser engine.

Linux and Windows are supported. macOS is a target, but is less tested; see the [platform build notes](BUILDING.md).

## Philosophy

- **Local first, connected by choice.** The library and local reader don’t depend on an account. Discovery uses AniList; syncing is optional.
- **Fewer steps, not fewer choices.** Quick Switcher, saved filters, and Up Next save clicks without hiding the regular pages or controls.
- **Stay useful while loading.** Keep available cached results visible during a refresh instead of replacing them with an empty page when a request fails.
- **Keep the user in control.** Approve providers before using them, choose what syncs, and unlink local chapters without deleting the source files.

## How it was built

I directed the frontend’s look, feel, and features, and used AI to assist with implementation. I wrote the original backend core myself and later audited the backend.

I also develop [Yoru](https://github.com/metehan120/yoru). ZanUI gives the framework a real workload: scrolling poster grids, wide title details, and large manga pages. In a matched Vulkan Home-scroll test, the Yoru frontend used **0.324–0.354 ms of whole-process CPU time per present**, versus **0.868–0.875 ms** for the old egui frontend, which has since been removed. [Why Yoru fits, how I measured it, and what the result doesn’t prove](docs/yoru-performance.md).

## Take part

See [how to contribute](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md). To report a security problem, follow the [security policy](SECURITY.md) instead of opening an issue.

## License

Copyright © 2026 Metehan

From version 2.1, ZanUI is free software under the [GNU General Public License](LICENSE), version 3 or, at your option, any later version ([read it on the website](https://zanuiapp.moe/license.html)). It comes with no warranty. You can use, change and share it, but if you share a changed version, you have to share its source code under the same license. ZanUI 2.0 and earlier stay under the [MIT License](https://github.com/Metehan120/zanui/blob/0.2.0/LICENSE), and so does the [demo provider](zanui-backend/tests/demo-manga-provider.wat), so you can license a provider based on it as you like.

The [terms of service](https://zanuiapp.moe/terms.html) cover the app and the website.

### Third-party notices

ZanUI uses fonts and libraries by other people, such as the Lucide icons, Adobe’s fallback font and jemalloc. They keep their own licenses. See the [third-party notices](THIRD_PARTY_NOTICES.md), also [on the website](https://zanuiapp.moe/notices.html).
