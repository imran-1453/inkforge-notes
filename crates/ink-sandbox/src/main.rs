//! Windows live drawing & 240 Hz CSV/JSON A/B replay workbench (`egui`/`winit`).
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-012`).

use ink_contracts::{InkVertex, RawTouchSample};
use ink_math::passthrough_tessellate;

fn main() {
    let demo_samples = [
        RawTouchSample {
            x: 10.0,
            y: 20.0,
            force: 0.4,
            ..RawTouchSample::default()
        },
        RawTouchSample {
            x: 25.0,
            y: 40.0,
            force: 0.7,
            ..RawTouchSample::default()
        },
    ];
    let mut vertices = [InkVertex::default(); 8];
    let count = passthrough_tessellate(&demo_samples, &mut vertices);
    println!(
        "InkForge Sandbox ready (Day-1 headless smoke test: tessellated {count} vertices). \
         Implement full egui/winit interactive canvas in T-012."
    );
}
