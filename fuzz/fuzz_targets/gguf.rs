#![no_main]
#![forbid(unsafe_code)]
use rlq_model::QuantizationLayout;
use std::io::Cursor;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = rlq_model::gguf(Cursor::new(data));
    // Exercise the stricter parser even when the input would be ineligible
    // as a parent. A file cannot be a smaller version of itself.
    let parent = QuantizationLayout::default()
        .add_parent(Cursor::new(data))
        .map(|(layout, _)| layout)
        .unwrap_or_default();
    assert!(parent.check_output(Cursor::new(data)).is_err());
});
