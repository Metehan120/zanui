# Updates

What changed in each version of ZanUI, newest first. Your library and settings carry over when you update.

[Download the latest version](https://github.com/Metehan120/zanui/releases/latest) · [All features](FEATURES.md)

## ZanUI 2.2 (`0.2.2`)

A backend and performance update. Most of it is under the hood: ZanUI loads sooner and waits less. There are also a few new options, mostly in **Settings → Content**.

**The backend changes in this update were directed and audited by [Metehan120](https://github.com/Metehan120), the developer of ZanUI.**

### Performance

- Cached posters and pages are ready sooner after launch. ZanUI now closes its cache properly on exit, so it no longer has to repair it at every start. In a test with a 274 MB cache, opening it went from about 560 ms to under 1 ms. The first start after updating still repairs it once.
- Posters already on disk no longer wait behind slow downloads.
- Saving a new poster no longer waits for the disk each time: about 0.1 ms instead of 3.4 ms in the same kind of test.
- Long lists show what has arrived instead of waiting for all of it: the calendar with **All**, staff credits, the titles of a character, and the order of **Continue Watching**. If a later part fails, staff credits, characters and the calendar keep what they have.
- The page of a title no longer waits for its artwork.
- Covers and banners stay in place when a page updates while it's open, instead of loading and fading in again.

### Backend

- The memory cache, the request registry, and the library and provider job queues no longer use a shared lock, so unrelated work doesn't wait for each other.
- Settings changed in two places at the same moment no longer overwrite each other.
- An error in one reader save no longer stops the saves after it.

### New

- **Mark titles in my library:** cards of titles you've added have another color. It's off by default.
- **Hidden genres:** pick genres to leave out of Home, Discover and recommendations. Searching by name, or choosing the genre in the filters, still finds them.
- **Spoilers:** keep them hidden, show them only for titles you've completed, or always show them.
- **Count online chapters as progress**, in **Settings → Providers**: finishing an online chapter now counts in your library, as a local one does. AniList follows your sync settings. It's on by default.
- **Up Next** moved from Home to its own tab in **My Library**.
- **Refresh for characters and studios:** the top bar button and `F5` now load the lists, a character or a studio again from AniList.
- Manga pages show the characters and staff buttons separately. To have one button on every page, turn on **Always combine characters and staff** in **Settings → Appearance**.
- On title pages, the buttons sit beside the title in smaller windows too.
- Type an exact cache limit in GiB or request spacing in ms, instead of only dragging the slider.
- **Compact**, in **Settings → Storage & network**, shrinks the cache file without deleting anything.

## ZanUI 2.1 (`0.2.1`)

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
