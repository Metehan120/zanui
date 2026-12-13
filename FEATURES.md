# ZanUI features

[Back to the README](README.md)

## Navigation and search

- **Quick Switcher:** Press `Ctrl+K` (`⌘K` on macOS) to jump to a main page, a named section, or a title in your local library. Try **Airing Calendar**, **Discover Filters**, **Up Next**, **My Lists**, or **Manga Providers**. Same-page jumps scroll without adding history; cross-page jumps preserve Back. With an empty query, the switcher shows up to three distinct titles opened in the current session.
- Use ↑/↓ to select, Enter to open, and Esc to dismiss. Choose an explicit Anime or Manga search, or press `Ctrl+Enter` (`⌘Enter`) to search with the top bar’s current media type. Typing alone does not submit a search. `Ctrl+Shift+K` (`⌘⇧K`) focuses the regular search field.
- **Fuzzy title matching** works in the Quick Switcher, the Library filter, and the title picker for custom lists. It checks available English, romaji, and native titles regardless of your display language. It can match a mistyped word prefix, including swapped adjacent letters: for example, `cowbo bebob` can match *Cowboy Bebop*. Very short queries stay literal.
- **Search suggestions** can complete known titles or offer a **Did you mean?** correction when there isn’t a literal suggestion. The app can also look up suggestions from AniList. Press `Tab` to accept a completion without submitting; you can still submit the original text instead. The typo matching is for finding and suggesting titles, not a guarantee that AniList will return results for a misspelled query.
- **Search history** restores the title, media type, and filters together. History chips summarize the saved filters; clearing the history is a separate action.
- **Saved filters:** Search and Discover have separate named presets that persist across launches. Applying a Search preset leaves the typed title unchanged. Apply presets without closing the popup to try another set of filters immediately.
- **Quick preview:** `Alt`-click a title card to peek without leaving the current page. `Esc` closes the preview. Right-click for Preview, Details, cast, and AniList actions; library entries also offer editing, favorites, sync exclusion, and confirmed removal. Manga cards offer **Read local manga**.
- Page navigation, Back/Forward, refresh, and pagination have rebindable shortcuts. Configure or reset bindings in Settings.

| Default shortcut | Action |
| --- | --- |
| `Ctrl+K` | Quick Switcher |
| `Ctrl+Shift+K` | Focus Search |
| `Alt+1` through `Alt+9` | Home, Discover, Library, Characters, Statistics, Account, Search, Studios, Settings, respectively |
| `Alt+←` / `Alt+→` | Back / Forward |
| `F5` | Refresh the current view where supported |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous page where supported |

For bindings shown with `Ctrl`, use `⌘` on macOS.

## Anime and manga discovery

- **Home** has a rotating spotlight, Trending, Popular, and Upcoming feeds, and separate **Continue Watching** and **Continue Reading** shelves. Switch between Anime and Manga on Home, Discover, and Search.
- **Spotlight controls:** Use the arrows or dots to change the featured title without opening it. Clicking the cover opens Details. Reduced motion disables automatic rotation but leaves manual controls available. Home shelves scroll horizontally by wheel or drag and remember their offsets independently.
- **Discover and Search** let you browse and sort the AniList catalog with filters such as genre, format, status, and year. Anime has season filters; manga includes formats such as novels and one-shots and uses publication rather than airing filters.
- **Airing Calendar** groups upcoming and past scheduled episodes by local date in a month grid. **My Library** uses saved schedules; **All Airings** loads the public schedule for the selected month and keeps cached results visible if refresh fails. Use the month controls to browse and **Today** to return to the current month. Broadcast times are not streaming availability.
- **Recommended for you** on Anime Home suggests up to ten titles outside your library using genres from your watch history. It ranks cached candidates alongside AniList results and can show cached picks when AniList is unavailable. A refresh sends a matching genre to AniList, not your watch history or ratings.
- **Title details and previews** show synopses, scores, progress and release information, and available airing countdowns, related titles, and recommendations. Browse available cast and staff, follow studio and internal AniList links, and open cover or banner art at a larger size or save it locally. Use **Copy AniList link** from a title card’s context menu or by right-clicking **View on AniList** in Details.
- **Characters** supports browsing popular characters, name search, local favorites, title casts, and character profiles with related media. Character biographies hide marked spoilers until you opt to show them.
- **Studios** supports popular studios and producers, name search, local favorites, and browsing a studio’s anime catalog.

## Local library and statistics

- Keep anime and manga in one local library without signing in. Search, sort, or filter by media, status, and favorites, and switch between grid and list views.
- Choose **Manual Library** in the sidebar, then **Add manually** to track anime and manga without a catalog lookup. Set a title and optional episode, chapter, or volume totals, then track progress, status, scores, notes, favorites, and custom lists. Open a manual title’s detail page to attach a local poster or banner and save a description. For manual manga, **Read local manga** links chapter folders or CBZ/ZIP files and stores associations and bookmarks separately in `manual_reader/`. Manual titles stay in `library_manual.rkyv`, separate from AniList sync and the main library’s JSON backups.
- Edit progress directly from the library with quick increment and decrement controls. Set a default add behavior in Settings or choose a different add action from the title’s controls.
- Track status, ratings, personal notes, and episode or chapter progress. Manga volumes are tracked separately from chapters. Collection statistics use local progress; manga does not count toward watched episodes or watch time, and watch time requires known episode durations.
- **Up Next** can surface a recent confirmed airing you haven’t logged, a saved local manga position, and a daily pick from planned titles. Log one episode at a time with a 12-second Undo window. Selecting a card’s title or cover opens Details.
- **My Lists** lets you create, rename, and delete local custom lists. Removing a title from a list or deleting a list does not remove its titles from your library. Custom lists do not sync to AniList.
- **JSON backups** can be saved to a new file or copied to the clipboard. Import merges missing titles and removal markers without overwriting existing local entries. Backups include custom lists, but the in-app merge does not restore those lists. Backups do not contain sign-in tokens or reader positions.

## Optional AniList sign-in and sync

- Authorize in your browser and paste the token or redirect URL. Remembered tokens stay in the OS credential store, not the account archive. If the credential store is unavailable, you can still sign in for the session without a plaintext fallback. Signing out does not erase the local library or its account binding.
- **Sync** uploads eligible local edits and then pulls both media lists. **Pull** only downloads. Status, scores, notes, episode/chapter counts, and manga volumes can sync. Editing progress does not upload unchanged scores or notes. Favorites and custom lists stay local. Automatic sync after edits and periodic Sync/Pull are configurable separately.
- Pending edits from older library files that did not record which fields changed are kept local and excluded from sync. To sync those titles again, review the entry, re-enable sync, and edit the fields you want to upload.
- Keep entries local or exclude them from sync. Incoming pulls preserve pending edits and respect local removals. Removing a local title does not delete it from AniList; the **With Removed** actions can restore titles still on AniList. An incomplete pull does not merge a partial library, but uploads AniList already accepted are not rolled back.

## Manga reader

- From manga details or a card menu, choose **Read local manga** to link chapters to image folders or CBZ/ZIP archives. Scan a title directory for numbered chapter folders or files and preview conflicts before adding them. Folders can contain images directly, a `raw` image subdirectory, or one CBZ/ZIP archive. Removing an association clears its saved position without deleting the source files.
- Image folders and archives support JPG, PNG, WebP, and GIF pages. PDF, CBR/RAR, and EPUB are not supported. Large pages are downscaled as needed for GPU texture limits.
- The reader remembers per-chapter page positions, the last chapter, and reader preferences. It supports page and chapter navigation, fit and zoom, right-to-left keyboard navigation, continuous vertical **Webtoon** scrolling, and fullscreen with hideable controls.
- **Small reader controls:** Choose **Fit Width**, **Fit Page**, or **Zoom**. In fullscreen, `Ctrl` + wheel zooms and `Esc` returns to the windowed reader first. Adjacent chapters open at their own saved page. Webtoon layout is remembered per manga; slices share a column width and can be scrolled or dragged. If saving progress fails, you can retry or explicitly discard the unsaved position.
- **All-ages results only** in Manga Providers settings is on by default. Turning it off adds teen-rated titles from providers that support ratings. Restricted and unrated results always stay hidden, including when reopening a saved title.
- **Read online** reopens the last provider chapter and page for that manga after you have opened a chapter once. ZanUI remembers the provider and release IDs, rechecks approval, and refreshes the chapter list and page URLs. If the release is no longer listed, you can browse for another one. This does not save offline pages.
- **Download pages ahead** in Manga Providers settings or the online reader buffers up to three upcoming pages from the open provider chapter. It is on by default. You can turn it off for the current session. It does not save offline copies.
- Local page bookmarks are separate from library progress. Reading a local chapter can change an existing entry to **Reading**; reaching the end can advance its chapter count, but not its volume count. Those library edits follow your normal sync settings. Online bookmarks are separate and do not update library or AniList progress.

## Manga provider plugins

- Install a `.wasm` plugin under **Settings → Manga Providers** and approve it before use. Verification applies to the installed file; replacing it requires approval again. An installed but unverified plugin is unavailable in the reader.
- In manga details choose **Read → Read online**, then select a verified provider, a title match, and a chapter. Online chapters open in the same reader and resume at their saved page. Page availability depends on the installed provider. Plugins have no direct network, filesystem, or credential access; ZanUI handles permitted HTTPS requests. See the [manga provider tutorial and ABI](PROVIDERS.md) to build a plugin.

## Appearance, language, and diagnostics

- Choose a system, light, dark, or custom theme. Edit and import/export custom palettes, toggle translucent pages, adjust UI scale, and reduce motion. The Welcome setup and Settings let you choose English, Türkçe, or 日本語; the interface switches without restarting.
- **Appearance details:** Toggle the Home spotlight banner as a background and the accent tint on glass backgrounds separately. The palette editor previews changes and lets you start from the selected theme, with separate colors for the logo, accent, text, surfaces, and borders.
- The AniList title language is separate from the interface language. Missing preferred titles fall back to other titles; synopses are displayed as supplied by AniList. ZanUI includes a [Japanese fallback font and its license](font/ZanUIFallback-OFL.txt).
- Settings include default library add behavior, adult-content visibility, AniList request pacing, cache limits, scoped cache clearing, and notification preferences. Cached catalog data and artwork can remain usable across launches; new data and artwork may require a connection. Notification history is session-only. Open it from the sidebar without leaving the current page. Notification popups can be disabled or shown for a configurable duration; you can also control notices for new episodes and background metadata errors.
- **Cache controls:** Inspect usage and clear only images, only metadata, or both without deleting library entries, scores, notes, or favorites. Cached results can stay visible while refreshing or after a failed refresh. Clearing cached records may not immediately shrink the database file.
- The optional **frame timings** overlay helps diagnose UI performance. Each launch that reaches the UI also appends a timing record to `profiling/startup_time.log` in ZanUI’s platform-specific local application data directory, alongside the settings file. It measures entry into `main` through the first UI pass, not GPU presentation or background loading.
- Internal state uses versioned `.rkyv` archives with SHA-256 integrity checks. Library backups and theme exports include a SHA-256 checksum of the JSON payload, including when copied to the clipboard. Imports require a valid checksum.

## Optional Yoru frontend

The separate `zanui-yoru` binary is a work-in-progress port. It shares ZanUI’s local profile: the catalog cache, libraries, settings, reader links and positions, and saved AniList sign-in. The two frontends cannot open the same profile at the same time.

- Available: Home feeds, Discover and Search filters, title details and related titles, the Airing Calendar, Characters and Studios, the catalog and manual libraries, local statistics, settings and cache controls, and manual AniList Sync/Pull.
- Home has the rotating spotlight and the Trending, Popular, and Upcoming poster shelves. Use the Anime/Manga switch in the top bar, the spotlight arrows or dots, and each shelf’s arrows or View all link. Shelf offsets are remembered separately during the session. Reduced Motion disables automatic spotlight rotation.
- The top bar has navigation history, breadcrumbs, and title search. Press Ctrl+K (Cmd+K on macOS) to focus search. The bar is hidden in the manga reader.
- Discover uses chart tabs and a separate filter panel; Search groups its controls above the same poster cards. Discover, Search, and title recommendations load more results automatically as you scroll. New results append without changing your scroll position.
- The full-width reader hides the main navigation while reading. It opens image folders and CBZ/ZIP archives in paged or continuous mode. It also opens chapters from already-verified providers, limited to all-ages matches. Install or verify providers in egui.
- Catalog artwork loads from the existing disk cache as it scrolls into view and downloads on a cache miss. The 96 MiB residency limit applies to image payloads, not total process or GPU memory. Evicting artwork does not delete its disk cache entry.
- Short page and artwork fades and poster hover highlights follow the shared **Motion** preference. With **Reduced**, the UI updates instantly. Reader page turns do not animate.
- Yoru uses the same light, dark, and saved custom palette colors as egui. System mode follows the Linux desktop portal or the native window theme where available, with dark as the fallback. Settings can edit all nine palette colors, preview swatches, and load, export, or copy the same checksummed theme JSON. Save settings to apply a draft.
- Settings can export and copy catalog library backups, or merge them without overwriting local entries or restoring custom lists. The JSON format is compatible with egui.
- Use egui for features not yet ported, including personalized Home shelves, search suggestions and presets, the full Quick Switcher, custom lists, automatic sync, UI translations, and bulk chapter linking.

[Build and run the optional frontend](BUILDING.md#optional-yoru-frontend).

## Translation packs

The [English](languages/en.language), [Turkish](languages/tr.language), and [Japanese](languages/ja.language) packs are UTF-8 JSON bundled at build time. To edit a translation, preserve its key and format placeholders and rebuild. New keys must be present in all three packs.
