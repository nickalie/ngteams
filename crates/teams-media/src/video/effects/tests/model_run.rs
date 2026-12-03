//! What one run of the model on the GPU costs the CPU: the time of cubecl's channel threads (`DSU-*`, `DSD-*`) and of
//! the thread that runs the model, per run, back to back and at 30 runs a second, and how far its mask is from the
//! CPU's.

use std::path::Path;
use std::time::{Duration, Instant};

use cubecl::wgpu::WgpuDeviceKind;

use super::super::gpu::{self, farthest};
use super::super::segment::{self, Segment as _, model_input};
use super::ramp;

/// The CPU time so far of the threads whose name starts with one of `prefixes` (`/proc/self/task/*/schedstat`), ns.
pub(super) fn threads_time(prefixes: &[&str]) -> u64 {
    std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .filter_map(|task| {
            let path = task.ok()?.path();
            let name = std::fs::read_to_string(path.join("comm")).ok()?;
            prefixes.iter().any(|prefix| name.starts_with(prefix)).then_some(())?;
            run_time(&path.join("schedstat"))
        })
        .sum()
}

/// The first field of a `schedstat` file: the time on a CPU, ns.
fn run_time(schedstat: &Path) -> Option<u64> {
    std::fs::read_to_string(schedstat)
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The CPU of one run, in µs, and its wall time.
struct Cost {
    upstream: f64,
    downstream: f64,
    caller: f64,
    wall: Duration,
}

/// The mean cost of `runs` runs of the model on `input`, one each `every`.
fn per_run(gpu: &gpu::Gpu, input: &[f32], runs: u32, every: Duration) -> Cost {
    let caller = || run_time(Path::new("/proc/thread-self/schedstat")).unwrap_or(0);
    let start = (threads_time(&["DSU-"]), threads_time(&["DSD-"]), caller());
    let mut next = Instant::now();
    let mut wall = Duration::ZERO;
    for _ in 0..runs {
        let run = Instant::now();
        assert_eq!(gpu.segment(input).err(), None, "a timed run of the model failed");
        wall += run.elapsed();
        next += every;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let micros = |nanoseconds: u64| Duration::from_nanos(nanoseconds).as_secs_f64() * 1e6 / f64::from(runs);
    Cost {
        upstream: micros(threads_time(&["DSU-"]) - start.0),
        downstream: micros(threads_time(&["DSD-"]) - start.1),
        caller: micros(caller() - start.2),
        wall: wall / runs,
    }
}

/// The mean difference of two masks of the same size.
fn mean_apart(one: &[f32], other: &[f32]) -> f32 {
    let sum: f32 = one.iter().zip(other).map(|(one, other)| (one - other).abs()).sum();
    #[expect(clippy::cast_precision_loss, reason = "a mask's pixel count, far below 2^24")]
    let count = one.len().max(1) as f32;
    sum / count
}

/// QA of task 1264. Run it alone, in a release build (`cargo test --release -p teams-media model_run -- --ignored
/// --nocapture`): another test's runs of the model add to the channel threads.
#[test]
#[ignore = "a timing: run alone in a release build"]
fn one_gpu_model_run_costs_the_cpu() {
    let Ok(on_gpu) = gpu::prepare(&[WgpuDeviceKind::IntegratedGpu(0), WgpuDeviceKind::DiscreteGpu(0)]) else {
        println!("no GPU: nothing to time");
        return;
    };
    let input = model_input(&ramp(1280, 720));
    let gpu_mask = on_gpu.segment(&input).unwrap();
    let cpu_mask = segment::plan().and_then(|plan| plan.segment(&input)).unwrap();
    let apart = mean_apart(&gpu_mask, &cpu_mask);
    println!(
        "on {on_gpu:?}: the mask is {apart:.5} (mean) and {:.5} (max) from the CPU's",
        farthest(&gpu_mask, &cpu_mask)
    );
    assert!(apart < 1.0 / 255.0, "the GPU's mask is {apart} from the CPU's");
    let _ = per_run(&on_gpu, &input, 60, Duration::ZERO);
    for (label, every) in [
        ("back to back", Duration::ZERO),
        ("at 30 a second", Duration::from_micros(33_333)),
    ] {
        let cost = per_run(&on_gpu, &input, 300, every);
        println!(
            "{label}: DSU {:.0} µs, DSD {:.0} µs, caller {:.0} µs per run, {:?} a run: DSU+DSD {:.1}% of a core at 30 \
             a second",
            cost.upstream,
            cost.downstream,
            cost.caller,
            cost.wall,
            (cost.upstream + cost.downstream) * 30.0 / 1e4
        );
    }
}
