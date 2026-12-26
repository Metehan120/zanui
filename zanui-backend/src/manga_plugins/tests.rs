use super::*;

const DEMO: &str = include_str!("../../tests/demo-manga-provider.wat");

fn compile(wat: &str) -> Result<MangaPlugin, String> {
    MangaPlugin::compile(&wat::parse_str(wat).unwrap())
}

fn assert_rejected(wat: &str, message: &str) {
    let error = compile(wat).err().expect("plugin should be rejected");
    assert!(error.contains(message), "unexpected error: {error}");
}

#[test]
fn provider_calls_return_typed_results_in_order() {
    let plugin = compile(DEMO).unwrap();
    assert_eq!(plugin.manifest().id, "demo");
    let titles = plugin.search("Demo").unwrap();
    assert_eq!(titles[0].title, "Demo");
    let chapters = plugin.chapters(&titles[0].id).unwrap();
    assert_eq!(chapters[0].label, "12.5");
    let pages = plugin.pages(&chapters[0].id).unwrap();
    let remote = crate::backend::manga_pages::RemoteChapter::new(pages).unwrap();
    assert_eq!(remote.len(), 1);
    assert!(remote.hosts().contains("upload.wikimedia.org"));
    assert!(plugin.search("").is_err());
}

#[test]
fn title_ratings_hide_unknown_and_unrated_titles_in_every_mode() {
    let results = || {
        serde_json::from_str::<Vec<ProviderTitle>>(
            r#"[
        {"id":"family","title":"Family","rating":"all_ages"},
        {"id":"teen","title":"Teen","rating":"teen"},
        {"id":"adult","title":"Adult","rating":"adult"},
        {"id":"unknown","title":"Unknown","rating":"new_unrecognized_rating"},
        {"id":"missing","title":"Missing"}
    ]"#,
        )
        .unwrap()
    };
    for (declared, filter, expected) in [
        (true, TitleFilter::AllAges, vec!["family"]),
        (true, TitleFilter::Teen, vec!["family", "teen"]),
        (true, TitleFilter::Adult, vec!["family", "teen", "adult"]),
        (false, TitleFilter::Adult, vec!["family"]),
    ] {
        let mut titles = results();
        filter_titles(&mut titles, declared, filter);
        assert_eq!(
            titles
                .iter()
                .map(|title| title.id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn rejects_imports_start_initial_memory_and_missing_exports() {
    assert_rejected(
        "(module (import \"wasi_snapshot_preview1\" \"fd_write\" (func)))",
        "may not import",
    );
    assert_rejected("(module (func $start) (start $start))", "start function");
    assert_rejected("(module (memory (export \"memory\") 257))", "instantiate");
    assert_rejected(
        "(module (memory (export \"memory\") i64 1))",
        "Invalid WebAssembly module",
    );
    assert_rejected("(module (memory (export \"memory\") 1))", "zanui_manifest");
    assert_rejected(
        &DEMO.replace("zanui_request", "other_request"),
        "zanui_request",
    );
}

#[test]
fn rejects_bad_manifest_and_bounds() {
    assert_rejected(
        &DEMO.replace("api_version\\22:1", "api_version\\22:3"),
        "API version 3",
    );
    assert_rejected(
        &DEMO.replace("\\22demo\\22", "\\22../x\\22"),
        "Invalid manga provider ID",
    );
    assert_rejected(
        &DEMO.replace("(i64.const 61)", "(i64.const 4097)"),
        "size limit",
    );
    assert_rejected(
        &DEMO.replace("(i64.const 61)", "(i64.const -4294967235)"),
        "out-of-bounds",
    );
    assert_rejected(
        &DEMO.replace("(i64.const 61)", "(i64.const 1)"),
        "Invalid plugin JSON",
    );
}

#[test]
fn guest_execution_and_memory_are_bounded() {
    assert_rejected(
        &DEMO.replace(
            "(i64.const 61)",
            "(loop $forever (br $forever)) (i64.const 61)",
        ),
        "fuel",
    );
    let plugin = compile(&DEMO.replace(
        "(i32.const 1024))",
        "(loop $forever (br $forever)) (i32.const 1024))",
    ))
    .unwrap();
    assert!(plugin.search("Demo").unwrap_err().contains("fuel"));
    let plugin =
        compile(&DEMO.replace("(i32.const 1024))", "(memory.grow (i32.const 256)))")).unwrap();
    assert!(
        plugin
            .search("Demo")
            .unwrap_err()
            .contains("invalid request buffer")
    );
}

const CATALOG_HOST: &str = "catalog.provider.dev";
const CATALOG_URL: &str = "https://catalog.provider.dev/search?q=Demo";
const GET_REQUEST: &str = r#"{"get":"https://catalog.provider.dev/search?q=Demo"}"#;

const ECHO_RESPONSE: &str = r#"
    (if (global.get $requested) (then unreachable))
    (i64.or (i64.shl (i64.extend_i32_u (local.get $ptr)) (i64.const 32))
            (i64.extend_i32_u (local.get $len)))
"#;

fn v2(host: Option<&str>, request: &str, response: &str) -> String {
    catalog_module(host, request, response, None)
}

fn catalog_module(
    host: Option<&str>,
    request: &str,
    response: &str,
    api_key: Option<bool>,
) -> String {
    fn wat_bytes(text: &str) -> String {
        text.bytes().map(|byte| format!("\\{byte:02x}")).collect()
    }

    let mut manifest = serde_json::json!({
        "id": "demo",
        "name": "Demo",
        "version": "1.0.0",
        "api_version": 2,
    });
    if let Some(host) = host {
        manifest["catalog_host"] = host.into();
    }
    if let Some(api_key) = api_key {
        manifest["api_key"] = api_key.into();
    }
    let manifest = manifest.to_string();
    format!(
        r#"(module
            (memory (export "memory") 16)
            (global $requested (mut i32) (i32.const 0))
            (data (i32.const 0) "{}")
            (data (i32.const 512) "{}")
            (func (export "zanui_manifest") (result i64) (i64.const {}))
            (func (export "zanui_alloc") (param i32) (result i32) (i32.const 4096))
            (func (export "zanui_request") (param i32 i32) (result i64)
                (global.set $requested (i32.const 1))
                (i64.const {}))
            (func (export "zanui_response") (param $ptr i32) (param $len i32) (result i64)
                {response}))"#,
        wat_bytes(&manifest),
        wat_bytes(request),
        manifest.len(),
        (512_u64 << 32) | request.len() as u64,
    )
}

#[test]
fn catalog_manifest_requires_canonical_host_and_response_export() {
    assert!(compile(DEMO).unwrap().manifest().catalog_host.is_none());
    assert_rejected(
        &v2(Some(CATALOG_HOST), GET_REQUEST, ECHO_RESPONSE).replace("\\3a\\32\\2c", "\\3a\\31\\2c"),
        "catalog_host",
    );
    for host in [
        None,
        Some("https://catalog.provider.dev"),
        Some("catalog.provider.dev:443"),
        Some("catalog.provider.dev/"),
        Some("Catalog.provider.dev"),
        Some("catalog.provider.dev."),
        Some("127.0.0.1"),
        Some("127.1"),
        Some("catalog.localhost"),
    ] {
        assert_rejected(&v2(host, GET_REQUEST, ECHO_RESPONSE), "catalog_host");
    }
    let wat = v2(Some(CATALOG_HOST), GET_REQUEST, ECHO_RESPONSE);
    assert_rejected(
        &wat.replace("zanui_response", "other_response"),
        "zanui_response",
    );
    assert_rejected(
        &v2(Some(CATALOG_HOST), GET_REQUEST, "(i64.const 0)")
            .replace("(param $len i32)", "(param $len i64)"),
        "zanui_response",
    );
    assert_eq!(
        compile(&wat).unwrap().manifest().catalog_host.as_deref(),
        Some(CATALOG_HOST)
    );
}

#[tokio::test]
async fn async_calls_delegate_to_v1_without_host_approval() {
    let plugin = compile(DEMO).unwrap();
    assert_eq!(
        plugin.search_online("Demo", None).await.unwrap(),
        plugin.search("Demo").unwrap()
    );
    assert_eq!(
        plugin.chapters_online("title-a", None).await.unwrap(),
        plugin.chapters("title-a").unwrap()
    );
    assert_eq!(
        plugin.pages_online("chapter-a", None).await.unwrap(),
        plugin.pages("chapter-a").unwrap()
    );
}

#[tokio::test]
async fn catalog_requires_exact_approval_before_request() {
    let plugin = compile(&v2(Some(CATALOG_HOST), GET_REQUEST, ECHO_RESPONSE)).unwrap();
    assert!(
        plugin
            .search("Demo")
            .unwrap_err()
            .contains("online catalog")
    );
    for approved in [
        None,
        Some("Catalog.provider.dev"),
        Some("other.provider.dev"),
    ] {
        // The empty query would give a different error if validated before approval.
        let error = plugin.search_online("", approved).await.unwrap_err();
        assert!(error.contains("has not been approved"), "{error}");
    }
}

#[tokio::test]
async fn catalog_rejects_non_get_envelopes_before_fetching() {
    for request in [
        r#"[]"#,
        r#"["https://catalog.provider.dev"]"#,
        r#"{"post":"https://catalog.provider.dev"}"#,
        r#"{"get":["https://catalog.provider.dev"]}"#,
        r#"{"get":"https://catalog.provider.dev","body":"x"}"#,
        r#"{"get":"https://catalog.provider.dev","format":"xml"}"#,
        r#"{"get":"https://catalog.provider.dev","get":"https://other.provider.dev"}"#,
    ] {
        let plugin = compile(&v2(Some(CATALOG_HOST), request, ECHO_RESPONSE)).unwrap();
        let error = plugin
            .search_online("Demo", Some(CATALOG_HOST))
            .await
            .unwrap_err();
        assert!(error.contains("Invalid plugin JSON"), "{error}");
    }
}

#[tokio::test]
async fn catalog_get_cannot_leave_the_approved_host() {
    let request = r#"{"get":"https://other.provider.dev/data"}"#;
    let plugin = compile(&v2(Some(CATALOG_HOST), request, ECHO_RESPONSE)).unwrap();
    let error = plugin
        .search_online("Demo", Some(CATALOG_HOST))
        .await
        .unwrap_err();
    assert!(
        error.contains("does not match the approved host"),
        "{error}"
    );
}

#[tokio::test]
async fn catalog_fetches_once_and_passes_raw_bytes_to_a_fresh_instance() {
    let mut response = String::from(
        "(if (i32.ne (i32.load8_u (local.get $ptr)) (i32.const 10)) (then unreachable))",
    );
    response.push_str(ECHO_RESPONSE);
    let plugin = compile(&v2(Some(CATALOG_HOST), GET_REQUEST, &response)).unwrap();
    let titles: Vec<ProviderTitle> = plugin
        .request_online_with(
            Request::Search { query: "Demo" },
            Some(CATALOG_HOST),
            |host, url, format| async move {
                assert_eq!(format, CatalogFormat::Json);
                assert_eq!(host, CATALOG_HOST);
                assert_eq!(url, CATALOG_URL);
                Ok(b"\n[{\"id\":\"title-a\",\"title\":\"Demo\"}]".to_vec())
            },
        )
        .await
        .unwrap();
    assert_eq!(
        titles,
        [ProviderTitle {
            id: "title-a".into(),
            title: "Demo".into(),
            rating: None,
        }]
    );
}

#[tokio::test]
async fn html_catalog_passes_operation_and_bounds_to_the_guest() {
    let request = r#"{"get":"https://catalog.provider.dev/data","format":"html"}"#;
    let response = r#"(if (i32.ne (i32.load8_u (local.get $ptr)) (i32.const 83)) (then unreachable))
        (local.set $ptr (i32.add (local.get $ptr) (i32.const 1)))
        (local.set $len (i32.sub (local.get $len) (i32.const 1)))"#;
    let plugin = compile(&v2(
        Some(CATALOG_HOST),
        request,
        &format!("{response}{ECHO_RESPONSE}"),
    ))
    .unwrap();
    let results: Vec<ProviderTitle> = plugin
        .request_online_with(
            Request::Search { query: "Demo" },
            Some(CATALOG_HOST),
            |host, _, format| async move {
                assert_eq!(host, CATALOG_HOST);
                assert_eq!(format, CatalogFormat::Html);
                Ok(br#"[{"id":"safe-title","title":"Demo"}]"#.to_vec())
            },
        )
        .await
        .unwrap();
    assert_eq!(results[0].id, "safe-title");
    for (body, expected) in [
        (vec![255], "not valid UTF-8"),
        (vec![b' '; MAX_CATALOG_INPUT_BYTES], "size limit"),
    ] {
        let error = plugin
            .request_online_with::<Vec<ProviderTitle>, _>(
                Request::Search { query: "Demo" },
                Some(CATALOG_HOST),
                |_, _, _| async move { Ok(body) },
            )
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

fn installed_weebcentral() -> (TempDir, MangaPlugin) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../example_plugings/weebcentral/target/wasm32-unknown-unknown/release/weebcentral_test_plugin.wasm");
    let dir = TempDir::new();
    let store = PluginStore::at(dir.0.join("installed"));
    let row = store
        .install(&source)
        .expect("build the WeebCentral WASM example before running this test");
    assert!(matches!(
        store.load_verified(&row.id),
        Err(VerifiedLoadError::Unverified)
    ));
    store.trust(&row.id, row.fingerprint.unwrap()).unwrap();
    let plugin = store.load_verified(&row.id).unwrap();
    (dir, plugin)
}

#[tokio::test]
#[ignore = "build the standalone WeebCentral WASM example first"]
async fn weebcentral_example_uses_the_verified_provider_pipeline() {
    use crate::manga_pages::RemoteChapter;

    let (_dir, plugin) = installed_weebcentral();
    let host = plugin.manifest().catalog_host.as_deref();
    assert_eq!(host, Some("weebcentral.com"));
    let series = "01J76XY7JB4PBRG03G3EN1KCC1";
    let chapter = "01J11111111111111111111111";
    let titles: Vec<ProviderTitle> = plugin.request_online_with(Request::Search { query: "Yotsuba" }, host, |host, url, format| async move {
        assert_eq!(host, "weebcentral.com");
        assert!(url.starts_with("https://weebcentral.com/search/data?text=Yotsuba&"));
        assert!(url.contains("&adult=False&"));
        assert_eq!(format, CatalogFormat::Html);
        Ok(format!(r#"<span class="tooltip tooltip-bottom" data-tip="Yotsuba&amp;!"><a href="/series/{series}/Yotsuba">Yotsuba</a></span>"#).into_bytes())
    }).await.unwrap();
    assert_eq!(titles[0].id, series);
    let chapters: Vec<ProviderChapter> = plugin.request_online_with(Request::Chapters { title_id: &titles[0].id }, host, |_, url, format| async move {
        assert_eq!(url, format!("https://weebcentral.com/series/{series}/full-chapter-list"));
        assert_eq!(format, CatalogFormat::Html);
        Ok(format!(r#"<a href="/chapters/{chapter}"><span class="grow flex items-center gap-2"><span>Chapter 1</span></span></a>"#).into_bytes())
    }).await.unwrap();
    assert_eq!(chapters[0].id, chapter);
    let pages: Vec<ProviderPage> = plugin.request_online_with(Request::Pages { chapter_id: &chapters[0].id }, host, |_, url, format| async move {
        assert_eq!(url, format!("https://weebcentral.com/chapters/{chapter}/images?is_prev=False&reading_style=long_strip"));
        assert_eq!(format, CatalogFormat::Html);
        Ok(br#"<img src="https://cdn.provider.dev/2.png"><img src="https://cdn.provider.dev/1.png">"#.to_vec())
    }).await.unwrap();
    assert_eq!(pages[0].url, "https://cdn.provider.dev/2.png");
    let source = RemoteChapter::new(pages).unwrap();
    assert_eq!(source.len(), 2);
    assert!(source.hosts().contains("cdn.provider.dev"));
}

#[tokio::test]
#[ignore = "requires the built WeebCentral example and live network access"]
async fn weebcentral_example_live_demo() {
    use crate::manga_pages::RemoteChapter;

    let (_dir, plugin) = installed_weebcentral();
    let host = plugin.manifest().catalog_host.as_deref();
    for (query, expected) in [
        ("Yotsuba", &["Yotsuba&!"][..]),
        ("Doraemon", &["Doraemon", "Doraemon's Long Tales"][..]),
        ("Chii's Sweet Home", &["Chii's Sweet Home"][..]),
    ] {
        let titles = plugin
            .search_online(query, host)
            .await
            .unwrap_or_else(|error| panic!("search {query}: {error}"));
        for name in expected {
            let title = titles
                .iter()
                .find(|title| &title.title == name)
                .unwrap_or_else(|| panic!("missing {name} in {titles:?}"));
            let chapters = plugin
                .chapters_online(&title.id, host)
                .await
                .unwrap_or_else(|error| panic!("chapters for {name}: {error}"));
            let chapter = chapters
                .first()
                .unwrap_or_else(|| panic!("no chapter for {name}"));
            let pages = plugin
                .pages_online(&chapter.id, host)
                .await
                .unwrap_or_else(|error| panic!("pages for {name}: {error}"));
            let source = RemoteChapter::new(pages).expect("valid reader page URLs");
            assert!(source.len() > 1, "{name} returned fewer than two pages");
            let first_page = source
                .fetch(0)
                .await
                .unwrap_or_else(|error| panic!("first page for {name}: {error}"));
            assert!(!first_page.is_empty());
        }
    }
}

#[tokio::test]
async fn catalog_bounds_input_and_requires_the_v1_array_output() {
    let plugin = compile(&v2(Some(CATALOG_HOST), GET_REQUEST, ECHO_RESPONSE)).unwrap();
    for (body, expected) in [
        (vec![], "size limit"),
        (vec![b' '; MAX_CATALOG_INPUT_BYTES + 1], "size limit"),
        (
            b"{broken JSON".to_vec(),
            "Catalog response is not valid JSON",
        ),
        (
            br#"{"get":"https://catalog.provider.dev"}"#.to_vec(),
            "Invalid plugin JSON",
        ),
        (br#"[{"id":"title-a"}]"#.to_vec(), "Invalid plugin JSON"),
    ] {
        let error = plugin
            .request_online_with::<Vec<ProviderTitle>, _>(
                Request::Search { query: "Demo" },
                Some(CATALOG_HOST),
                |_, _, _| async move { Ok(body) },
            )
            .await
            .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let path =
            std::env::temp_dir().join(format!("zanui-plugin-{:016x}", u64::from_ne_bytes(random)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn install_is_a_validated_copy_and_invalid_rows_are_removable() {
    let dir = TempDir::new();
    let source = dir.0.join("demo.wasm");
    let directory = dir.0.join("installed");
    let store = PluginStore::at(directory.clone());
    assert!(store.list().unwrap().is_empty());
    fs::write(&source, b"not wasm").unwrap();
    assert!(store.install(&source).is_err());
    assert!(!directory.exists());

    fs::write(&source, wat::parse_str(DEMO).unwrap()).unwrap();
    assert_eq!(store.install(&source).unwrap().id, "demo");
    assert!(
        store
            .install(&source)
            .unwrap_err()
            .contains("already installed")
    );
    fs::remove_file(&source).unwrap();
    let reopened = PluginStore::at(directory);
    assert_eq!(
        reopened.list().unwrap()[0].manifest.as_ref().unwrap().name,
        "Demo"
    );
    assert!(reopened.remove("../demo").is_err());
    assert!(reopened.load("demo").is_ok());

    let installed = reopened.module_path("demo").unwrap();
    fs::write(&installed, b"corrupt").unwrap();
    let rows = reopened.list().unwrap();
    assert_eq!(rows[0].id, "demo");
    assert!(rows[0].manifest.is_err());
    assert!(!rows[0].trusted);
    assert_eq!(rows[0].fingerprint, None);
    reopened.remove("demo").unwrap();
    assert!(reopened.list().unwrap().is_empty());
}

fn install_demo(dir: &TempDir) -> (PluginStore, PathBuf, InstalledPlugin) {
    let source = dir.0.join("demo.wasm");
    fs::write(&source, wat::parse_str(DEMO).unwrap()).unwrap();
    let store = PluginStore::at(dir.0.join("installed"));
    let row = store.install(&source).unwrap();
    (store, source, row)
}

#[test]
fn exact_install_fingerprint_and_approval_survive_reopening() {
    let dir = TempDir::new();
    let (store, source, row) = install_demo(&dir);
    let bytes = fs::read(source).unwrap();
    let fingerprint = row.fingerprint.unwrap();
    assert_eq!(fingerprint, <[u8; 32]>::from(Sha256::digest(&bytes)));
    assert_eq!(
        fs::read(store.module_path(&row.id).unwrap()).unwrap(),
        bytes
    );
    let manifest = row.manifest.unwrap();
    assert_eq!(manifest.name, "Demo");
    assert!(!row.trusted);
    assert!(matches!(
        store.load_verified(&row.id),
        Err(VerifiedLoadError::Unverified)
    ));
    assert!(store.trust(&row.id, [0; 32]).is_err());
    assert!(!store.list().unwrap()[0].trusted);

    store.trust(&row.id, fingerprint).unwrap();
    let directory = store.directory.clone();
    drop(store);
    let reopened = PluginStore::at(directory);
    let listed = reopened.list().unwrap().pop().unwrap();
    assert!(listed.trusted);
    assert_eq!(listed.fingerprint, Some(fingerprint));
    assert_eq!(listed.manifest.unwrap(), manifest);
    let plugin = reopened.load_verified(&row.id).unwrap();
    assert_eq!(plugin.manifest(), &manifest);
    assert_eq!(plugin.search("Demo").unwrap()[0].title, "Demo");
}

#[test]
fn changed_bytes_require_a_new_approval_before_guest_validation() {
    let dir = TempDir::new();
    let (store, _, row) = install_demo(&dir);
    let id = &row.id;
    let fingerprint = row.fingerprint.unwrap();
    store.trust(id, fingerprint).unwrap();
    let module = store.module_path(id).unwrap();
    let changed = wat::parse_str(DEMO.replace("(i64.const 61)", "unreachable")).unwrap();
    fs::write(&module, &changed).unwrap();
    assert!(
        store
            .load(id)
            .err()
            .unwrap()
            .contains("manifest call failed")
    );
    assert!(matches!(
        store.load_verified(id),
        Err(VerifiedLoadError::Unverified)
    ));
    assert!(store.trust(id, Sha256::digest(&changed).into()).is_err());

    let changed = wat::parse_str(DEMO.replace("1.0.0", "2.0.0")).unwrap();
    fs::write(&module, &changed).unwrap();
    let listed = store.list().unwrap().pop().unwrap();
    assert_eq!(listed.manifest.unwrap().version, "2.0.0");
    assert!(!listed.trusted);
    assert_ne!(listed.fingerprint, Some(fingerprint));
    assert!(store.trust(id, fingerprint).is_err());
    assert!(matches!(
        store.load_verified(id),
        Err(VerifiedLoadError::Unverified)
    ));
    store.trust(id, listed.fingerprint.unwrap()).unwrap();
    assert_eq!(store.load_verified(id).unwrap().manifest().version, "2.0.0");
}

#[test]
fn missing_or_malformed_approval_fails_closed_and_reinstall_clears_trust() {
    let dir = TempDir::new();
    let (store, source, row) = install_demo(&dir);
    let id = &row.id;
    let fingerprint = row.fingerprint.unwrap();
    let approval = store.approval_path(id).unwrap();
    store.trust(id, fingerprint).unwrap();
    let mut malformed = fingerprint.to_vec();
    malformed.push(0);
    fs::write(&approval, malformed).unwrap();
    assert!(matches!(
        store.load_verified(id),
        Err(VerifiedLoadError::Unverified)
    ));
    store.trust(id, fingerprint).unwrap();
    assert!(store.install(&source).is_err());
    assert!(store.load_verified(id).is_ok());
    store.remove(id).unwrap();
    assert_eq!(
        fs::symlink_metadata(&approval).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    // A sidecar left behind by an out-of-band removal must not bless a new install.
    fs::write(&approval, fingerprint).unwrap();
    let reinstalled = store.install(&source).unwrap();
    assert!(!reinstalled.trusted);
    assert_eq!(reinstalled.fingerprint, Some(fingerprint));
    assert!(!store.list().unwrap()[0].trusted);
    assert!(matches!(
        store.load_verified(id),
        Err(VerifiedLoadError::Unverified)
    ));
}

#[derive(Default)]
struct TestKeys(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl CredentialBackend for TestKeys {
    fn get(&self, id: &str) -> Result<String, CredentialError> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or(CredentialError::Missing)
    }

    fn set(&self, id: &str, key: &str) -> Result<(), CredentialError> {
        self.0.lock().unwrap().insert(id.into(), key.into());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), CredentialError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

#[tokio::test]
async fn api_key_requires_approved_opt_in_and_survives_reopening() {
    let dir = TempDir::new();
    let source = dir.0.join("keyed.wasm");
    let wasm = |api_key| {
        wat::parse_str(catalog_module(
            Some(CATALOG_HOST),
            GET_REQUEST,
            ECHO_RESPONSE,
            api_key,
        ))
        .unwrap()
    };
    let keys = Arc::new(TestKeys::default());
    let mut store = PluginStore::at(dir.0.join("installed"));
    store.credentials = keys.clone();
    fs::write(&source, wasm(None)).unwrap();
    let row = store.install(&source).unwrap();
    let fingerprint = row.fingerprint.unwrap();
    assert!(!row.manifest.unwrap().api_key);
    store.trust("demo", fingerprint).unwrap();
    assert!(store.set_api_key("demo", fingerprint, "test-key").is_err());
    assert!(
        store
            .load_verified("demo")
            .unwrap()
            .catalog_api_key()
            .await
            .unwrap()
            .is_none()
    );
    store.remove("demo").unwrap();

    fs::write(&source, wasm(Some(true))).unwrap();
    let row = store.install(&source).unwrap();
    let fingerprint = row.fingerprint.unwrap();
    assert!(row.manifest.unwrap().api_key);
    assert!(store.set_api_key("demo", fingerprint, "test-key").is_err());
    assert!(store.load("demo").unwrap().catalog_api_key().await.is_err());
    store.trust("demo", fingerprint).unwrap();
    let plugin = store.load_verified("demo").unwrap();
    assert!(
        plugin
            .search_online("Demo", Some(CATALOG_HOST))
            .await
            .unwrap_err()
            .contains("Set one")
    );
    assert!(store.set_api_key("demo", [0; 32], "test-key").is_err());
    assert!(store.set_api_key("demo", fingerprint, "test\nkey").is_err());
    assert!(keys.0.lock().unwrap().is_empty());
    store.set_api_key("demo", fingerprint, "test-key").unwrap();
    let reference = store.provider_path("demo", "key-ref").unwrap();
    assert_eq!(fs::read(reference).unwrap(), fingerprint);

    let mut reopened = PluginStore::at(store.directory.clone());
    reopened.credentials = keys.clone();
    let plugin = reopened.load_verified("demo").unwrap();
    let key = plugin.catalog_api_key().await.unwrap().unwrap();
    assert_eq!(key, "test-key");
    assert!(key.is_sensitive());
    reopened.clear_api_key("demo", fingerprint).unwrap();
    assert!(plugin.catalog_api_key().await.is_err());
    assert!(keys.0.lock().unwrap().is_empty());

    reopened
        .set_api_key("demo", fingerprint, "new-key")
        .unwrap();
    let modified = wasm(Some(false));
    let installed = reopened.module_path("demo").unwrap();
    fs::write(installed, &modified).unwrap();
    assert!(reopened.load_verified("demo").is_err());
    reopened
        .trust("demo", Sha256::digest(&modified).into())
        .unwrap();
    assert!(plugin.catalog_api_key().await.is_err());
    assert!(keys.0.lock().unwrap().is_empty());

    reopened.remove("demo").unwrap();
    let row = reopened.install(&source).unwrap();
    reopened.trust("demo", row.fingerprint.unwrap()).unwrap();
    reopened
        .set_api_key("demo", row.fingerprint.unwrap(), "another-key")
        .unwrap();
    reopened.remove("demo").unwrap();
    assert!(keys.0.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn approval_symlink_is_ignored_and_replaced_without_touching_target() {
    let dir = TempDir::new();
    let (store, _, row) = install_demo(&dir);
    let id = &row.id;
    let fingerprint = row.fingerprint.unwrap();
    let approval = store.approval_path(id).unwrap();
    let external = dir.0.join("external");
    fs::write(&external, fingerprint).unwrap();
    std::os::unix::fs::symlink(&external, &approval).unwrap();
    assert!(!store.list().unwrap()[0].trusted);
    assert!(matches!(
        store.load_verified(id),
        Err(VerifiedLoadError::Unverified)
    ));
    fs::write(&external, b"keep this").unwrap();
    store.trust(id, fingerprint).unwrap();
    assert_eq!(fs::read(external).unwrap(), b"keep this");
    assert!(fs::symlink_metadata(approval).unwrap().is_file());
    assert!(store.load_verified(id).is_ok());
}
