#[cfg(any(
    all(
        feature = "jemalloc",
        any(
            feature = "rsmalloc",
            feature = "system-allocator",
            feature = "mimalloc",
            feature = "hardened-malloc"
        )
    ),
    all(
        feature = "rsmalloc",
        any(
            feature = "system-allocator",
            feature = "mimalloc",
            feature = "hardened-malloc"
        )
    ),
    all(
        feature = "system-allocator",
        any(feature = "mimalloc", feature = "hardened-malloc")
    ),
    all(feature = "mimalloc", any(feature = "hardened-malloc")),
))]
compile_error!(
    "allocator features are mutually exclusive; select only one of jemalloc, rsmalloc, \
     system-allocator, mimalloc, or hardened-malloc. To replace the default allocator for ZanUI, \
     use --no-default-features --features <allocator>"
);

#[cfg(all(
    feature = "jemalloc",
    not(windows),
    not(any(
        feature = "rsmalloc",
        feature = "system-allocator",
        feature = "mimalloc",
        feature = "hardened-malloc"
    ))
))]
#[global_allocator]
static ALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(
    feature = "rsmalloc",
    target_os = "linux",
    target_arch = "x86_64",
    target_env = "gnu",
    not(any(
        feature = "jemalloc",
        feature = "system-allocator",
        feature = "mimalloc",
        feature = "hardened-malloc"
    ))
))]
#[global_allocator]
static ALLOC: rsmalloc::v2::alloc::RSMalloc = rsmalloc::v2::alloc::RSMalloc::new_default();

#[cfg(all(
    feature = "mimalloc",
    not(any(
        feature = "jemalloc",
        feature = "rsmalloc",
        feature = "system-allocator",
        feature = "hardened-malloc"
    ))
))]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(all(
    feature = "hardened-malloc",
    not(any(
        feature = "jemalloc",
        feature = "rsmalloc",
        feature = "system-allocator",
        feature = "mimalloc"
    ))
))]
#[global_allocator]
static ALLOC: hardened_malloc::HardenedMalloc = hardened_malloc::HardenedMalloc;

// Rust uses the system allocator when no custom allocator is selected for the target.
#[cfg(test)]
mod tests {
    use std::alloc::{Layout, alloc, alloc_zeroed, dealloc, realloc};

    #[test]
    fn global_allocator_preserves_data_when_growing() {
        let layout = Layout::from_size_align(32, 16).unwrap();
        unsafe {
            let ptr = alloc(layout);
            assert!(!ptr.is_null());
            ptr.write_bytes(0xa5, layout.size());

            let grown = realloc(ptr, layout, 8192);
            if grown.is_null() {
                dealloc(ptr, layout);
                panic!("allocator failed to grow allocation");
            }
            assert!(
                std::slice::from_raw_parts(grown, layout.size())
                    .iter()
                    .all(|&byte| byte == 0xa5)
            );
            dealloc(grown, Layout::from_size_align(8192, 16).unwrap());
        }
    }

    #[test]
    fn global_allocator_supports_overaligned_and_zeroed_allocations() {
        // Include a size that is not a multiple of its requested alignment.
        for (size, align) in [(37, 8), (37, 64), (8193, 4096)] {
            let layout = Layout::from_size_align(size, align).unwrap();
            unsafe {
                let ptr = alloc_zeroed(layout);
                assert!(!ptr.is_null());
                assert_eq!(ptr as usize % align, 0);
                assert!(
                    std::slice::from_raw_parts(ptr, size)
                        .iter()
                        .all(|&byte| byte == 0)
                );
                ptr.write_bytes(0x5a, size);
                dealloc(ptr, layout);
            }
        }
    }
}
