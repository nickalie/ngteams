use std::time::{Duration, Instant};

use super::{Clocks, Fate, Meter, Report, SAMPLES, Stage, StageSummary, ThreadCpu, Threads, Timed, shares, time_in};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn a_window_gives_the_mean_the_p95_and_the_max_of_each_stage_timed() {
    let clocks = Clocks::new();
    for value in 1..=100 {
        clocks.record(Stage::Refine, ms(value));
    }
    clocks.record(Stage::Send, ms(3));
    assert_eq!(
        clocks.take(),
        vec![
            StageSummary {
                stage: Stage::Refine,
                count: 100,
                mean: Duration::from_micros(50_500),
                p95: ms(95),
                max: ms(100),
            },
            StageSummary {
                stage: Stage::Send,
                count: 1,
                mean: ms(3),
                p95: ms(3),
                max: ms(3),
            },
        ]
    );
}

#[test]
fn a_window_starts_empty_after_it_is_taken() {
    let clocks = Clocks::new();
    clocks.record(Stage::Decode, ms(40));
    assert_eq!(clocks.take().len(), 1);
    assert!(clocks.take().is_empty());
    clocks.record(Stage::Decode, ms(2));
    let summary = clocks.take();
    assert_eq!((summary[0].count, summary[0].max, summary[0].p95), (1, ms(2), ms(2)));
}

#[test]
fn the_p95_comes_from_the_first_samples_and_the_count_mean_and_max_from_all() {
    let clocks = Clocks::new();
    for _ in 0..SAMPLES {
        clocks.record(Stage::Model, ms(1));
    }
    clocks.record(Stage::Model, ms(1026));
    let summary = &clocks.take()[0];
    assert_eq!(summary.count, 1025);
    assert_eq!(summary.p95, ms(1));
    assert_eq!(summary.max, ms(1026));
    assert_eq!(summary.mean, ms(2));
}

#[test]
fn a_stage_is_timed_only_on_a_timed_thread_and_without_the_stages_inside_it() {
    let clocks = Clocks::new();
    assert_eq!(time_in(&clocks, Stage::Compose, || 7), 7);
    assert!(clocks.take().is_empty(), "this thread is not timed");
    let timed = Timed::start();
    assert!(super::timed());
    time_in(&clocks, Stage::Compose, || {
        std::thread::sleep(ms(5));
        time_in(&clocks, Stage::Refine, || std::thread::sleep(ms(30)));
    });
    drop(timed);
    assert!(!super::timed());
    let summary = clocks.take();
    let compose = &summary.iter().find(|s| s.stage == Stage::Compose).unwrap().max;
    let refine = &summary.iter().find(|s| s.stage == Stage::Refine).unwrap().max;
    assert!(*refine >= ms(30), "{refine:?}");
    assert!(*compose >= ms(5) && *compose < ms(30), "{compose:?}");
}

#[test]
fn the_meter_closes_a_window_at_each_period_and_keeps_it() {
    static CLOCKS: Clocks = Clocks::new();
    let start = Instant::now();
    CLOCKS.record(Stage::Decode, ms(99));
    let mut meter = Meter::with(&CLOCKS, ms(10_000), start);
    CLOCKS.record(Stage::Convert, ms(4));
    meter.frame(Fate::Sent);
    meter.frame(Fate::Dropped);
    meter.frame(Fate::Adapted);
    meter.frame(Fate::Adapted);
    assert_eq!(meter.tick(start + ms(9_999)), None);
    let report = meter.tick(start + ms(10_000)).unwrap();
    assert_eq!(
        (report.window, report.frames, report.dropped, report.adapted),
        (ms(10_000), 4, 1, 2)
    );
    assert_eq!(report.stages.len(), 1, "the window before the meter is thrown away");
    assert_eq!(report.stages[0].stage, Stage::Convert);
    assert_eq!(super::last(), Some(report));
    assert_eq!(meter.tick(start + ms(19_999)), None);
    let next = meter.tick(start + ms(20_500)).unwrap();
    assert_eq!(
        (next.window, next.frames, next.dropped, next.adapted),
        (ms(10_500), 0, 0, 0)
    );
    assert!(next.stages.is_empty());
}

#[test]
fn the_cpu_share_is_the_run_time_of_each_group_over_the_window() {
    let before = [
        (1, Threads::Camera, 1_000_000_000),
        (2, Threads::Gpu, 0),
        (9, Threads::Gpu, 5),
    ];
    let after = [
        (1, Threads::Camera, 8_500_000_000),
        (2, Threads::Gpu, 2_000_000_000),
        (3, Threads::Gpu, 1_000_000_000),
    ];
    assert_eq!(
        shares(&before, &after, ms(10_000)),
        vec![
            ThreadCpu {
                threads: Threads::Camera,
                cores: 0.75,
            },
            ThreadCpu {
                threads: Threads::Gpu,
                cores: 0.3,
            },
        ]
    );
    assert!(shares(&before, &after, Duration::ZERO).is_empty());
    assert!(shares(&before, &[], ms(1)).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn the_threads_are_known_by_their_names() {
    assert_eq!(Threads::of("teams-media-cam"), Some(Threads::Camera));
    assert_eq!(Threads::of("teams-media-seg"), Some(Threads::Segmentation));
    assert_eq!(Threads::of("DSU-97-0"), Some(Threads::Gpu));
    assert_eq!(Threads::of("DSD-1-0"), Some(Threads::Gpu));
    assert_eq!(Threads::of("teams-media-vid"), None);
}

#[test]
fn each_group_of_threads_has_a_name() {
    for threads in Threads::ALL {
        assert!(!threads.name().is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_run_time_of_a_named_thread_is_read_from_proc() {
    let (tid, found) = std::thread::Builder::new()
        .name("teams-media-cam".into())
        .spawn(|| {
            let started = Instant::now();
            while started.elapsed() < ms(20) {
                std::hint::spin_loop();
            }
            let link = std::fs::read_link("/proc/thread-self").unwrap();
            let tid: u64 = link.file_name().unwrap().to_str().unwrap().parse().unwrap();
            (tid, super::run_times())
        })
        .unwrap()
        .join()
        .unwrap();
    let ours = found.iter().find(|(id, _, _)| *id == tid).unwrap();
    assert_eq!(ours.1, Threads::Camera);
    assert!(ours.2 > 0, "{ours:?}");
}

#[test]
fn the_log_line_names_each_stage_and_group() {
    let report = Report {
        window: ms(10_000),
        frames: 300,
        dropped: 2,
        adapted: 99,
        stages: vec![StageSummary {
            stage: Stage::Refine,
            count: 300,
            mean: Duration::from_micros(4_250),
            p95: ms(6),
            max: ms(9),
        }],
        cpu: vec![ThreadCpu {
            threads: Threads::Camera,
            cores: 0.74,
        }],
        ended: Instant::now(),
    };
    assert_eq!(
        report.line(),
        "camera timings over 10.0 s: 300 frames, 2 dropped, 99 adapted; refine n=300 mean 4.25 p95 6.00 max 9.00 ms; cpu camera 74%"
    );
    let names: Vec<_> = Stage::ALL.iter().map(|stage| stage.name()).collect();
    assert_eq!(
        names,
        [
            "decode",
            "to_i420",
            "segment",
            "model",
            "refine",
            "compose",
            "self_view",
            "send"
        ]
    );
}
