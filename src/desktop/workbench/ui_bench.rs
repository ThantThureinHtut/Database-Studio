//! Opt-in native benchmark. No saved session, updates, SQL or external input.
use super::*;
use crate::desktop::{init_desktop, initialize_tls_provider, workbench_window_options};
use std::{mem::MaybeUninit, time::Instant};

const WARMUP: usize = 24;
const SAMPLES: usize = 120;
const SCENES: [&str; 9] = [
    "welcome",
    "grid",
    "resize",
    "editor",
    "search",
    "search-nav",
    "settings",
    "settings-local",
    "closed",
];

pub(in crate::desktop) fn run() {
    if cfg!(feature = "explorer-sample") {
        panic!("Use the standard app for this test");
    }
    let start = Instant::now();
    initialize_tls_provider();
    application()
        .with_assets(crate::desktop::chrome::DesktopAssets)
        .run(move |cx| {
            init_desktop(cx);
            let mut options = workbench_window_options(cx);
            let fullscreen =
                std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--fullscreen"));
            if fullscreen {
                options.window_bounds = options
                    .window_bounds
                    .map(|bounds| WindowBounds::Fullscreen(bounds.get_bounds()));
            }
            let before_window = start.elapsed();
            let (window, owner) = crate::desktop::open_workbench(options, cx, |window, cx| {
                println!(
                    "window_us={}",
                    (start.elapsed() - before_window).as_micros()
                );
                window.set_window_title("DataStudio • UI benchmark");
                cx.new(|cx| Workbench::new(window, cx, SessionStartup(Ok(None))))
            })
            .expect("open benchmark window");
            cx.activate(true);
            window
                .update(cx, move |_, window, cx| {
                    window.activate_window();
                    println!(
                        "init_us={} viewport={:?} scale={} refresh={:?}",
                        before_window.as_micros(),
                        window.viewport_size(),
                        window.scale_factor(),
                        window.refresh_interval(cx)
                    );
                    Run {
                        owner,
                        start,
                        fullscreen,
                        scene: 0,
                        frame: 0,
                        draw: Vec::with_capacity(SAMPLES),
                        times: Vec::with_capacity(SAMPLES + 1),
                        inactive: 0,
                    }
                    .next(window, cx);
                })
                .expect("activate benchmark window");
        });
}

struct Run {
    owner: Entity<Workbench>,
    start: Instant,
    fullscreen: bool,
    scene: usize,
    frame: usize,
    draw: Vec<u64>,
    times: Vec<Instant>,
    inactive: usize,
}

impl Run {
    fn next(mut self, window: &mut Window, cx: &mut App) {
        if self.fullscreen && self.scene == 0 && self.frame == 0 && !window.is_fullscreen() {
            assert!(
                self.start.elapsed().as_secs() < 10,
                "Mac did not enter full screen"
            );
            window.on_next_frame(move |window, cx| self.next(window, cx));
            return;
        }
        if self.frame == WARMUP + SAMPLES {
            self.times.push(Instant::now());
            self.report();
            self.scene += 1;
            if self.scene == SCENES.len() {
                cx.quit();
                return;
            }
            self.frame = 0;
            self.draw.clear();
            self.times.clear();
            self.inactive = 0;
        }
        let scene = SCENES[self.scene];
        if self.frame == 0 {
            self.owner.update(cx, |view, cx| match scene {
                "grid" => {
                    let mut draft = ConnectionEntry::Sample.draft();
                    draft.select_engine(Engine::SqlServer);
                    assert!(!draft.live);
                    assert_eq!(view.save_profile(None, draft, None, window, cx), Some(0));
                }
                "editor" => {
                    view.explorer_width = DEFAULT_EXPLORER_WIDTH;
                    view.reveal_tab(0, Tab::Query, window, cx);
                }
                "search" => view.show_quick_open(window, cx),
                "settings" => {
                    window.close_dialog(cx);
                    view.open_workspace_settings(window, cx);
                }
                "closed" => {
                    window.close_dialog(cx);
                    view.close_tab_set(0, &[Tab::Object, Tab::Query], window, cx);
                }
                _ => {}
            });
        }
        if self.frame == WARMUP {
            assert_eq!(window.is_fullscreen(), self.fullscreen);
            println!(
                "measuring={} fullscreen={} viewport={:?}",
                scene,
                self.fullscreen,
                window.viewport_size()
            );
            assert_eq!(
                window.has_active_dialog(cx),
                matches!(
                    scene,
                    "settings" | "settings-local" | "search" | "search-nav"
                )
            );
            let view = self.owner.read(cx);
            match scene {
                "grid" | "resize" => assert!(view.profiles[0].object_results.is_some()),
                "editor" => assert!(view.tab == Tab::Query),
                "closed" => assert!(
                    !view.profiles[0].object_open
                        && !view.profiles[0].query_open
                        && view.profiles[0].object_results.is_none()
                ),
                _ => {}
            }
        }
        let now = Instant::now();
        if scene == "resize" {
            self.owner.update(cx, |view, _| {
                view.explorer_width = px(320. + (self.frame % 120).abs_diff(60) as f32 * 2.)
            });
        }
        // GPUI presents the dirty scene after this callback. Time scene construction
        // separately from callback intervals, which also include pacing and submission.
        match scene {
            "search-nav" => {
                use gpui_kit::component::input::{MoveDown, MoveUp};
                if self.frame.is_multiple_of(2) {
                    window.dispatch_action(Box::new(MoveDown), cx);
                } else {
                    window.dispatch_action(Box::new(MoveUp), cx);
                }
            }
            "settings-local" => {}
            _ => window.refresh(),
        }
        let arena = window.draw(cx);
        let drawn = now.elapsed();

        arena.clear(cx);

        if self.scene == 0 && self.frame == 0 {
            println!("first_draw_us={}", self.start.elapsed().as_micros());
        }
        if self.frame >= WARMUP {
            self.times.push(now);
            self.draw.push(drawn.as_micros() as u64);
            self.inactive += usize::from(!window.is_window_active());
        }
        self.frame += 1;
        window.on_next_frame(move |window, cx| self.next(window, cx));
    }

    fn report(&mut self) {
        let mut intervals: Vec<_> = self
            .times
            .windows(2)
            .map(|t| (t[1] - t[0]).as_micros() as u64)
            .collect();
        let fps = SAMPLES as f64 / (self.times[SAMPLES] - self.times[0]).as_secs_f64();
        let mut usage = MaybeUninit::<libc::rusage_info_v0>::uninit();
        // SAFETY: RUSAGE_INFO_V0 selects this exact buffer layout. Read only on success.
        let usage = unsafe {
            let result = libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V0,
                usage.as_mut_ptr().cast(),
            );
            assert_eq!(result, 0);
            usage.assume_init()
        };
        let mut report = serde_json::json!({
            "scene":SCENES[self.scene], "n":SAMPLES, "inactive":self.inactive,
            "fps":fps, "rss":usage.ri_resident_size, "footprint":usage.ri_phys_footprint
        });
        add_timings(&mut report, &mut intervals, &mut self.draw);
        println!("{report}");
    }
}

fn add_timings(report: &mut serde_json::Value, intervals: &mut [u64], draw: &mut [u64]) {
    // Sorting for the percentiles also gives us the worst frame at no extra cost.
    report["interval_us"] = percentiles(intervals).into();
    report["draw_us"] = percentiles(draw).into();
    report["max_interval_us"] = intervals.last().copied().into();
    report["max_draw_us"] = draw.last().copied().into();
    for (key, limit) in [("over_25ms", 25_000), ("over_50ms", 50_000)] {
        report[key] = (intervals.len() - intervals.partition_point(|&us| us <= limit)).into();
    }
}

fn percentiles(values: &mut [u64]) -> [u64; 2] {
    values.sort_unstable();
    [50, 95].map(|p| values[(p * values.len()).div_ceil(100) - 1])
}

#[cfg(test)]
mod tests {
    #[test]
    fn separates_slow_frames_from_normal_thirty_hz_intervals() {
        let mut report = serde_json::json!({});
        super::add_timings(
            &mut report,
            &mut [50_001, 25_000, 33_333, 50_000],
            &mut [1_250, 8_000, 1_000, 2_000],
        );
        assert_eq!(report["over_25ms"], 3);
        assert_eq!(report["over_50ms"], 1);
        assert_eq!(report["max_interval_us"], 50_001);
        assert_eq!(report["max_draw_us"], 8_000);
    }

    #[test]
    fn reports_nearest_rank_median_and_p95() {
        let mut values: Vec<_> = (1..=120).rev().collect();
        assert_eq!(super::percentiles(&mut values), [60, 114]);
    }
}
