//! Run with `cargo bench -p fare-solver-engine --bench m1` on an idle machine.

use std::error::Error;
use std::hint::black_box;
use std::time::{Duration, Instant};

use fare_solver_engine::solve_json;
use policy_core::compile_json;
use serde_json::{json, Value};

const HSL: &[u8] =
    include_bytes!("../../../conformance/CF-SYS-HSL/ab-day-with-abc-single/policy.json");
const RIDES: &[u8] =
    include_bytes!("../../../conformance/CF-SYS-HSL/ab-day-with-abc-single/events.json");
const AT: &str = "2026-06-11T00:00:00Z";

// Calibrate batch size so both short and long histories get measurable samples.
fn measure<T, E: Error>(name: &str, run: impl Fn() -> Result<T, E>) -> Result<(), E> {
    let batch = |count| {
        let start = Instant::now();
        for _ in 0..count {
            black_box(run()?);
        }
        Ok::<_, E>(start.elapsed())
    };
    batch(1)?;
    let mut count = 1_u32;
    while batch(count)? < Duration::from_millis(40) {
        count *= 2;
    }
    let mut samples = [Duration::ZERO; 7];
    for sample in &mut samples {
        *sample = batch(count)? / count;
    }
    samples.sort_unstable();
    println!(
        "{name:28} {:?} median ({count} iterations/sample)",
        samples[3]
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    measure("compile HSL", || compile_json(black_box(HSL)))?;
    let policy = compile_json(HSL)?;
    measure("solve HSL", || solve_json(&policy, black_box(RIDES), AT))?;
    measure("compile + solve HSL", || {
        let compiled =
            compile_json(black_box(HSL)).map_err(|e| std::io::Error::other(e.to_string()))?;
        solve_json(&compiled, black_box(RIDES), AT).map_err(std::io::Error::other)
    })?;

    let mut flat: Value = serde_json::from_slice(include_bytes!(
        "../../../conformance/CF-P01/flat-single/policy.json"
    ))?;
    flat["policy_id"] = json!("bench-flat");
    let policy = compile_json(&serde_json::to_vec(&flat)?)?;
    for count in [1, 16, 128, 512] {
        let bytes = flat_events(count)?;
        measure(&format!("solve flat x{count}"), || {
            solve_json(&policy, black_box(&bytes), AT)
        })?;
    }
    let tied = compile_json(include_bytes!(
        "../../../conformance/CF-EDGE-TIEBREAK/adversarial-product-priority/policy.json"
    ))?;
    let events = flat_events(14)?;
    measure("solve 14 tied pairs", || {
        solve_json(&tied, black_box(&events), AT)
    })?;
    Ok(())
}

fn flat_events(count: usize) -> serde_json::Result<Vec<u8>> {
    let events: Vec<_> = (0..count)
        .map(|index| {
            json!({
                "schema_version": "1", "account_ref": "acct_test_bench",
                "event_id": format!("evt_{index:04}"), "event_type": "validate",
                "occurred_at": "2026-06-10T12:00:00Z", "service": {"mode": "bus"},
                "source": {"source_id": "test", "source_sequence": index},
                "event_data": {"kind": "validate"}
            })
        })
        .collect();
    serde_json::to_vec(&events)
}
