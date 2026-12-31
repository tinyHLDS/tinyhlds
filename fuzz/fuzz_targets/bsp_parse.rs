#![no_main]

use gs_bsp::Bsp;
use libfuzzer_sys::fuzz_target;

// Any input must either fail to parse or give a map whose traces, point
// contents, and PVS/PAS rows can be computed without a panic.
fuzz_target!(|data: &[u8]| {
    let Ok(bsp) = Bsp::parse(data) else {
        return;
    };
    for hull in 0..4 {
        if let Some(h) = bsp.hull(0, hull) {
            let _ = h.trace([0.0, 0.0, 0.0], [64.0, 8.0, -32.0]);
            let _ = h.point_contents([1.0, -2.0, 3.0]);
        }
    }
    for leaf in 0..bsp.leaves.len().min(64) {
        let _ = bsp.leaf_pvs(leaf);
        let _ = bsp.leaf_pas(leaf);
    }
});
