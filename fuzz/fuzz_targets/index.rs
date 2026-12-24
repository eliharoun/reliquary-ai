#![no_main]
#![forbid(unsafe_code)]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    use sha2::Digest;
    let Ok(layout) = rlq_repair::Layout::new(&[1]) else {
        return;
    };
    let _ = rlq_repair::Index::verify(
        std::io::Cursor::new(data),
        layout,
        sha2::Sha256::digest(data).into(),
    );
});
