#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    gs_fuzz::delta_lst(data);
});
