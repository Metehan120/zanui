# Writing a manga provider for ZanUI

A provider tells ZanUI how to find titles, list chapters, and locate page images. Start with **API v1** if you can bundle the catalog in the plugin. Use **API v2** if each operation needs to read from a live catalog. Both versions are experimental.

## 1. Build and run the demo

Install `wat2wasm` from [WABT](https://github.com/WebAssembly/wabt). From the ZanUI repository root, build the [bundled demo](zanui-backend/tests/demo-manga-provider.wat):

```sh
wat2wasm zanui-backend/tests/demo-manga-provider.wat -o demo.wasm
```

1. Open **Settings → Providers**, install `demo.wasm`, and approve the **Demo** provider.
2. Open any manga’s details and choose **Read → Read online**. Select **Demo**, search, and open the result’s chapter **12.5**.
3. The reader should show one public sample image from Wikimedia Commons. The demo ignores the search text. Its catalog is local to the plugin, but the page image still needs a network connection.

Approval applies to the exact installed bytes. To test a changed build with the same provider ID, remove the old copy, install the new `.wasm`, and approve it again. Only install providers you trust: ZanUI can run the bounded `zanui_manifest` export during installation or listing, before you approve any provider network requests.

## 2. Turn the demo into your own provider

The demo is under the [MIT License](docs/licenses/provider-demo-MIT.txt), not the GPL like ZanUI itself, so you can choose the license of a provider based on it.

1. Copy `zanui-backend/tests/demo-manga-provider.wat` to a new `.wat` file. Change the manifest `id` and `name`. Keep `api_version` at `1` while working on the bundled catalog. For a first edit, `demo` → `mymg` and `Demo` → `MyMG` preserve the manifest’s byte length.
2. Replace the three response arrays in the WAT data segments: the results for `search`, the chapters for a title, and the ordered image URLs for a chapter. Use pages you have permission to serve. Keep title and chapter IDs stable across releases so existing bookmarks still identify the same chapter.
3. If you change a JSON string’s length, update the corresponding return value’s **low 32 bits** to its new UTF-8 byte count. Count the decoded JSON bytes, not the WAT escape sequences: `\22` is one byte. The **high 32 bits** hold the data segment’s offset. For example, the demo’s search result at offset `128` is `53` bytes, so it returns `(128 << 32) | 53`. If a response grows, move segments as needed so they do not overlap each other or the input buffer at offset `1024`.
4. Rebuild the `.wat` with `wat2wasm`, then install and test it as above. For a real provider, parse each UTF-8 request as JSON and dispatch on `op`; the demo’s single-byte check is only a fixture. Filter searches by `query`, look up chapters by `title_id`, and resolve pages by `chapter_id`. Return `[]` when a search has no matches. A chapter needs at least one page to open.

You can also use any language that produces a **core** `.wasm` module with the exports below. For Rust, start with a `cdylib` targeting `wasm32-unknown-unknown`, not a WASI target. Inspect the resulting module with `wasm-objdump -x` (also from WABT) to check the exports and make sure there are no imports or start section.

## 3. Connect a live catalog (API v2)

1. Set `api_version` to `2` and add `catalog_host` to the manifest. Use the bare hostname of your public HTTPS API, with no scheme, port, or path.
2. In `zanui_request`, map `search`, `chapters`, and `pages` to GET endpoints on that **same host**. Percent-encode query values and path segments; don’t concatenate raw titles, search text, or IDs into a URL. Return a JSON object such as `{"get":"https://catalog.example.com/search?q=Demo"}`. The hostname here is illustrative; substitute your real public API host.
3. Export `zanui_response`. ZanUI calls it with the catalog’s raw UTF-8 JSON bytes in a **fresh instance**. It will not receive the original request again or retain guest state from `zanui_request`. Make your endpoint responses self-describing, or normalize them on your server, so the response handler can tell which result array to return.
4. Test one search, one chapter list, and one chapter’s pages in ZanUI. Each operation gets one GET: a provider cannot follow redirects, make additional calls for pagination, set custom request headers, or use a login flow. Return a compact JSON response with an appropriate `Content-Type`. Image URLs in the final page array can be on a different public HTTPS host from the catalog.

### Optional catalog API key

For a catalog that requires a key, add `"api_key": true` to the existing API v2 manifest. Omit it or set it to `false` for an unauthenticated catalog. **Do not put the key itself in the manifest or WASM.** There is no API version change or additional export.

After approving the provider, users enter, replace, or clear the key in **Settings → Providers → API key**. ZanUI stores it in the OS credential store for that profile and approved provider build. An opted-in catalog needs a saved key before ZanUI makes a request. The key must be 1–1024 printable ASCII characters without spaces.

ZanUI sends the key as the `X-API-Key` header on catalog GETs to the exact approved `catalog_host`. It does not include the key in WASM inputs, URLs, or page-image requests. The catalog must not echo it back in its response. Replacing the approved build or uninstalling the provider clears its saved key.

### Optional HTML catalog responses

A v2 provider may return `{"get":"https://catalog.example.com/search?q=Demo","format":"html"}` to request one raw UTF-8 `text/html` response from its approved host. ZanUI passes the HTML to `zanui_response`, prefixed by one ASCII byte: `S` for search, `C` for chapters, or `P` for pages. The prefix counts toward the 512 KiB input limit. The provider parses the fragment in WASM and returns the same JSON result arrays as before. ZanUI does not render the HTML or run scripts. HTML requests do not support API keys, redirects, or custom headers.

Existing JSON catalogs omit `format` (or set it to `"json"`) and receive the original JSON body without a prefix.

### Optional title ratings

Providers using either API version can declare `"title_ratings": true` in the manifest and add `"rating": "all_ages"`, `"rating": "teen"`, or `"rating": "adult"` to each eligible search result. ZanUI can’t know or check a title’s age rating itself; it goes by what the provider says. Use a reliable age classification; do not label unknown results as all-ages or teen. If the age rating is unknown, use `adult`, so only people who turned on adult titles see it. Every other rating value is treated as restricted. Missing and restricted ratings stay hidden regardless of the setting. Providers that omit the capability can still be installed and return `all_ages` and `teen` titles, but need to declare it to include `adult` titles. ZanUI 2.0 and earlier also need it for `teen`, and always hide `adult` titles.

**Settings → Providers → All-ages results only** is **off by default**, so titles the provider rates `all_ages` or `teen` show unless people change it:

| Rating | By default | What changes it |
| --- | --- | --- |
| `all_ages` | Shown | Nothing, it always shows |
| `teen` | Shown | Turning on **All-ages results only** hides it |
| `adult` | Hidden | Turning on both **Settings → Content → Adult content** and **Settings → Providers → Adult titles (18+)** shows it, unless **All-ages results only** is on |
| Other or none | Hidden | Nothing, it never shows |

`adult` also needs `"title_ratings": true` in the manifest. **All-ages results only** applies to new searches and is off again after a restart; the two adult settings are saved. Resuming a saved chapter rechecks its title against the current filter before opening the chapter. Search requests are unchanged; the host filters the returned results.

## ABI reference

Use a core WebAssembly module with no imports (including WASI) or start function. Both versions export a 32-bit linear memory named `memory` and these functions:

| Export | Signature | Behavior |
| --- | --- | --- |
| `zanui_manifest` | `() -> i64` | Return a UTF-8 JSON object with `id`, `name`, `version`, and `api_version` (1 or 2). |
| `zanui_alloc` | `(len: i32) -> i32` | Return a writable buffer offset for `len` request bytes. |
| `zanui_request` | `(ptr: i32, len: i32) -> i64` | Read the request JSON and return the response JSON. |

Both `i64` results pack an unsigned byte offset in the high 32 bits and a byte
length in the low 32 bits. A manifest ID is 1–64 ASCII characters, starts with a
lowercase letter, and otherwise allows lowercase letters, digits, and hyphens.
Names and versions must be nonempty and are limited to 128 and 64 UTF-8 bytes.
Each request uses a fresh instance, so there is no need for a deallocation export.

| Request | Response |
| --- | --- |
| `{"op":"search","query":"Demo"}` | `[{"id":"title-a","title":"Demo","rating":"all_ages"}]` |
| `{"op":"chapters","title_id":"title-a"}` | `[{"id":"chapter-a","label":"12.5"}]` |
| `{"op":"pages","chapter_id":"chapter-a"}` | `[{"url":"https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png"}]` |

Return arrays in display or reading order. Use stable IDs; chapter labels are
not identifiers. Put the chapter number in the label, such as `12.5` or
`Vol. 2 Ch. 12.5`, so that finishing it can count as reading progress. API v1 has no host HTTP import: the plugin must supply its own
catalog and return page URLs. For trusted providers, ZanUI downloads pages from
the public HTTPS hosts they return, only on port 443 and without redirects or
proxies. With **Download pages ahead** enabled, the reader may fetch up to three
upcoming pages in the open chapter before the user reaches them. v1 and v2 use
the same page URLs and need no manifest or ABI changes; the in-memory buffer
is not offline storage. Page URLs cannot
contain credentials, and downloads are capped at 64 MiB per page. The host caps
module files at 2 MiB, guest memory at 16 MiB, manifests and requests at 4 KiB,
and responses at 256 KiB. Guest execution also has an instruction budget.

**API v2** adds live catalogs. The manifest also declares `catalog_host`, a
single bare public hostname such as `catalog.example.com`. `zanui_request` returns
`{"get":"https://catalog.example.com/…"}` instead of the result array. After the user
trusts the provider, ZanUI makes one HTTPS GET per operation, only to that
exact hostname. By default it accepts up to 512 KiB of JSON and passes the raw bytes to
`zanui_response(ptr: i32, len: i32) -> i64` in a fresh instance. Return the same
result array as in v1. Plugins do not receive direct network, filesystem, or
credential access.

The reader accepts up to 256 title matches, 1,024 chapters, and 512 pages per result. Title and chapter IDs must be unique within their result array and at most 256 UTF-8 bytes; titles and labels can be up to 512 bytes. IDs, titles, and labels cannot be blank or contain control characters. `zanui_alloc` must provide a writable range for its *actual* `len` argument, including the larger catalog body passed to `zanui_response` in v2.

## Troubleshooting

| What you see | What to check |
| --- | --- |
| Plugin fails to install | Inspect the WASM for imports, a start section, and missing exports. Check that the manifest pointer, byte length, and JSON are valid. |
| Provider isn’t available under **Read online** | Check **Settings → Providers** and approve the currently installed bytes. |
| Invalid response or empty results | Verify the packed pointer and length, the operation’s JSON shape, and the result limits. Search can return `[]`, but an empty page list cannot open a chapter. |
| Catalog request fails | Check the exact `catalog_host`, public DNS, HTTPS on port 443, HTTP 200, the requested JSON or HTML content type, and the 512 KiB response cap. Redirects and compressed responses are not accepted. |
| A chapter opens but a page won’t load | Check that the URL serves image bytes directly over public HTTPS, without a redirect or credentials, and fits the download and image decode limits. |

When working in the ZanUI repository, run `cargo test --locked -p zanui-backend --lib manga` to exercise the bundled fixture, the v2 catalog contract, and the provider limits.
