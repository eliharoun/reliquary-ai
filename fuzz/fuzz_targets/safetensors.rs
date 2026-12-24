#![no_main]
#![forbid(unsafe_code)]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = rlq_model::safetensors(std::io::Cursor::new(data));
});
