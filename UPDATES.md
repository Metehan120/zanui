# Updates

What changed in each version of ZanUI, newest first. Your library and settings carry over when you update.

[Download the latest version](https://github.com/Metehan120/zanui/releases/latest) · [All features](FEATURES.md)

## ZanUI 2.1 (`0.2.1`)

*Not released yet.*

### Updates and policies

- ZanUI tells you when there's a new version, with a button to download it. It never installs anything by itself.
- A popup sums up what changed when the terms or privacy policy change.
- Both checks run once a day. You can turn off each one, or check by hand: new versions in **Settings → Storage & network**, legal changes in **Settings → Advanced**.
- The welcome screen and Settings link to the terms and privacy policy.

The checks contact GitHub and zanuiapp.moe. The [privacy policy](https://zanuiapp.moe/privacy.html) covers this.

### Where to watch

- Anime pages have a **Where to watch** button. It lists the official streaming services on AniList, such as Crunchyroll or Netflix, and opens them in your browser. ZanUI doesn't stream anything itself.

### Quick Switcher

- It can open the page of any anime or manga, even if it isn't in your library. **Open the top … result**, under the searches, finds it on AniList. Suggestions open their page too, instead of a search.

### Notifications

- The list and popups are redesigned, with an icon for each kind of notification.
- Opening the list marks everything as read, and **Clear all** empties it.

### Adult content

- ZanUI asks if you're an adult before it turns on adult content. It asks again only after you've turned off every adult setting.
- **Adult titles (18+)**, a new setting that is off by default, shows titles your provider marks as adult. **Adult content** has to be on too.

### Look

- Miso the cat is the new logo, and the app has an icon in the window, the taskbar and the Windows `.exe`.
- The Linux download has an `install.sh` that adds ZanUI to your app menu, and an `uninstall.sh` that removes it without touching your library.

### Fixes

- **Go back** returns to where you were on the page instead of the top. To start at the top, turn off **Scroll from where you left off** in **Settings → Appearance**. My Library keeps its filters, and Characters and Studios reopen the one you were looking at.
- Windows no longer opens a console window beside the app.
- Text in the logo and buttons in some popups line up properly.

### License

- ZanUI is now under the GNU GPL, version 3 or later, instead of MIT. Using it is as free as before, but anyone who shares a changed version has to share its source code too. ZanUI 2.0 and earlier stay under MIT.

### For provider authors

- Search results can be rated `adult`. This needs `"title_ratings": true` in the manifest.
- Results rated `teen` now show without `"title_ratings": true`. ZanUI 2.0 hid them.

See [Write a provider](PROVIDERS.md).

### For people who build it

- The default allocator is now `jemalloc`, except on Windows, which uses the system one. To build without it, use `--no-default-features --features system-allocator`.
- The old egui interface is gone, and Yoru is always included. Remove `yoru` from your `--features`: for example, `--no-default-features --features mimalloc`.

## ZanUI 2.0 (`0.2.0`)

*December 26, 2026*

The whole interface was rebuilt on [Yoru](https://github.com/metehan120/yoru), a Rust framework that started as part of this app.

- **Reader:** controls beside the page, a cleaner fullscreen, and one Read button for local and online chapters.
- **Library:** a Manual Library for anything AniList lacks, progress you can log from Home, and sync that sends only what you edited.
- **Browsing:** filters that open over the results, new character pages, and a quick preview on middle-click.
- **Look:** any accent color, any font, your own Home layout, and a sidebar that shrinks to icons.
- **Setup:** a new welcome with live previews, and simpler settings that apply right away.
- **Speed:** about 60% less processor time scrolling Home [in my tests](docs/yoru-performance.md), and artwork that loads as you reach it.

## ZanUI 1.0 (`0.1.0`)

*December 2, 2026*

The first release.
