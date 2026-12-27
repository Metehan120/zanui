# Cache and request architecture

Disposable public data uses one `Storage` instance (`APP_STORAGE` in production).
Library files, backups, account metadata, and credentials are not cache records and
do not go through this service. The frontend's decoded/GPU image residency is also
separate from the backend's compressed artwork storage.

## Layers

- `storage.rs`: persistent byte records, original fetch timestamps, accounting,
  cached payload limits, recovery, and invalidation epochs.
- `requests.rs`: one concurrent per-key request coordinator per `Storage`. Separate
  clients sharing a storage handle share coordination; different stores are
  independent. The registry is a skip map, so different keys never wait for each
  other. Only finished requests are replaced or swept.
- `service.rs`: validated archive reads, GraphQL JSON-to-type parsing, typed-cache
  loading, and cancellation-safe admission. `RequestPolicy` explicitly chooses TTL,
  forced refresh, and stale-on-error for GraphQL requests.
- `storage.rs` commits artwork without waiting for the disk, and flushes it every
  8 MiB, with the next metadata write, or in `close()`, which the app calls on exit.
- `memory.rs`: bounded, generation-tagged metadata memory tiers. Reads and
  inserts use a concurrent map without a lock. An insert keeps a record that is
  newer by generation or fetch timestamp, so a delayed disk promotion cannot replace
  it. Simultaneous inserts may briefly exceed the capacity by one entry each.
- `cache.rs` and `databse.rs`: typed adapters for archived media details
  and query pages. `image.rs` keeps artwork-specific validation and download
  limits but uses the same storage-scoped request/admission machinery.
- `title_index.rs`: a title-only redb side table updated in the same transaction
  as typed media writes, evictions, and clears. Loads read only the index in batches of
  at most 64 KiB of encoded title values. Capture `revision()` before scheduling
  `load()` on a blocking worker; refresh when the captured token changes.

## On-disk cache format

Fresh databases start with zeroed total, image, and metadata byte counters.
`cache-v3.redb` remains in use: caches with valid split accounting retain their
entries, subject to the usual capacity policy. On initial file-backed open, a
cache with a total counter but missing split counters has its cache tables
reset atomically rather than migrated. Its records are fetched again as needed;
no database file or unrelated table is deleted. This reset is not attempted on
caller-supplied databases or during I/O recovery, which reject obsolete
accounting. The shared GraphQL and airing calendar caches now store typed rkyv
archives. Old JSON payloads are cache misses, not migrated; they are replaced on
refetch or removed by normal eviction. User data is not affected.

## Request lifecycle

1. Initialize shared storage off the async executor, or inject an existing handle.
2. Capture an invalidation epoch and acquire the exact request key's lease.
3. Recheck fresh cached data after acquiring the lease. Cache-only previews skip
   this lease entirely and may return stale data immediately.
4. Fetch and validate without holding a registry or invalidation gate. Unrelated
   keys remain concurrent; existing API pacing and image download limits apply.
5. Transfer the lease into the blocking admission worker. Cancelling its awaiting
   task cannot release same-key exclusion while a detached write is still running.
6. Return valid fetched data even if serialization, storage, capacity admission,
   or invalidation prevents caching it.

Stale fallbacks keep their original timestamps and are never rewritten as fresh.
For images and watching metadata, fallback is allowed on failure. Other public
JSON queries report refresh failures while callers can keep their earlier preview.
Explicit forced refreshes bypass fresh records but retain them on failure. Multiple
forced refresh calls are serialized, not merged into one forced fetch.

## Invalidation and concurrency

Manual `Storage::clear()` excludes guarded admissions and brackets the whole clear
attempt with an epoch change, including failed attempts. Requests begun or queued
before/during that clear cannot repopulate disk or metadata memory through the
service. Epoch capture uses atomic loads and does not wait on disk operations.
A fetched result may still be returned to its caller; frontend generation guards
remain responsible for rejecting obsolete UI results.

Automatic full capacity resets invalidate metadata memory and reject request
leases whose epoch is already obsolete when admission starts. Unlike manual
clear, they do **not** provide transaction-wide isolation against another capacity
reset that occurs after a commit's admission check. Image-only capacity eviction
does not invalidate unrelated metadata. These are cache-availability policies, not
transactions over user data.

The memory policy retains ordered-key eviction; it is not LRU and capacity is in
entries, not bytes. The persistent cache limits payload bytes, not the database file size; indexes, allocation overhead and free pages can make the file larger.

## Adding a public data source

- Choose a versioned namespace containing every response-affecting parameter:
  pagination, filters, sort, media kind, and local adult policy as applicable.
- Use `CacheService::load_graphql` with a parser that validates **all** requested-ID,
  completeness, and response-shape constraints before returning a typed payload.
  Read it with `cached_archived` or `read_archived`; bump the key namespace when
  the archived layout or parser semantics change.
- For other typed payloads, use `CacheService::load` with blocking cache
  read/write adapters. Its fetched value must be cloneable; artwork avoids copying
  large buffers by sharing them across admission.
- For one response populating multiple keys, acquire one shared request lease and
  write the related records in a single `commit` closure. This preserves request
  ordering but does not make separate `Storage::put` calls an atomic database batch.
- Never send authenticated account data through public caching. Do not change
  timestamps on a cache read or failed refresh.
- `commit` callbacks run under a shared invalidation gate: never call `clear()`
  from one, nor wait for work that needs to clear the same store.

## Validation

```sh
cargo check --profile perf_test --offline --locked --all-targets
```
