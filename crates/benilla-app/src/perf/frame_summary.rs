//! Sparse local frame-time summaries for the player build. No coordinates, per-frame
//! I/O or GPU synchronization. The interval covers the main loop, including waits.
use benilla_world::particles::buffer::EffectQuads;
use benilla_world::view::WorldCamera;
use benilla_world::weather::{WeatherKind, WeatherState};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::time::Instant;

use super::clock::main_thread_cpu_secs;
use crate::world_backdrop::WorldBackdrop;

#[derive(Default)]
pub(super) struct Samples {
    last: Option<(Instant, Option<f64>, Vec3, usize, UVec2)>,
    frames: Vec<f32>,
    elapsed: f32,
    worst: Peak,
}

#[derive(Default)]
struct Peak {
    ms: f32,
    main_ms: Option<f64>,
    turn: f32,
    mesh_delta: usize,
    weather: WeatherKind,
    density: f32,
    effects: usize,
}

impl Samples {
    fn reset(&mut self) {
        self.last = None;
        self.frames.clear();
        self.elapsed = 0.0;
        self.worst = Peak::default();
    }

    fn record(&mut self, peak: Peak) {
        self.elapsed += peak.ms;
        self.frames.push(peak.ms);
        if peak.ms > self.worst.ms {
            self.worst = peak;
        }
    }

    fn percentiles(&mut self) -> [f32; 3] {
        self.frames.sort_unstable_by(f32::total_cmp);
        [0.5, 0.95, 0.99]
            .map(|p| self.frames[((self.frames.len() - 1) as f32 * p).round() as usize])
    }
}

pub(super) fn sample(
    _main: bevy::ecs::system::NonSendMarker,
    mut samples: Local<Samples>,
    player: Option<Res<crate::player::Player>>,
    window: Query<&Window, With<PrimaryWindow>>,
    camera: Query<&GlobalTransform, With<WorldCamera>>,
    screen: Option<Res<crate::loading_screen::LoadingScreen>>,
    backdrop: Option<Res<WorldBackdrop>>,
    meshes: Option<Res<Assets<Mesh>>>,
    weather: Option<Res<WeatherState>>,
    fx: Option<Res<EffectQuads>>,
    shadow: Option<Res<benilla_world::ext_shadow::ExtShadowQuality>>,
) {
    let (Ok(window), Ok(camera), Some(backdrop)) = (window.single(), camera.single(), backdrop)
    else {
        samples.reset();
        return;
    };
    if !player.is_some_and(|p| p.active)
        || !window.focused
        || !window.visible
        || screen.is_some_and(|s| s.covering())
    {
        samples.reset();
        return;
    }
    let now = Instant::now();
    let cpu = main_thread_cpu_secs();
    let facing = camera.forward().as_vec3();
    let count = meshes.map_or(0, |m| m.len());
    let size = backdrop.render_size();
    let last = samples.last.replace((now, cpu, facing, count, size));
    let Some((start, prev_cpu, prev_facing, prev_count, prev_size)) = last else {
        return;
    };
    let ms = (now - start).as_secs_f32() * 1000.0;
    if size != prev_size || ms <= 0.0 || ms > 5000.0 {
        samples.reset();
        return;
    }
    let peak = if ms > samples.worst.ms {
        Peak {
            ms,
            main_ms: cpu.zip(prev_cpu).map(|(b, a)| (b - a) * 1000.0),
            turn: facing.angle_between(prev_facing).to_degrees(),
            mesh_delta: count.abs_diff(prev_count),
            weather: weather
                .as_deref()
                .map_or(WeatherKind::Fine, |w| w.effect_kind),
            density: weather.as_deref().map_or(0.0, |w| w.effect_density),
            effects: fx.map_or(0, |q| q.draws.len()),
        }
    } else {
        Peak { ms, ..default() }
    };
    samples.record(peak);
    if samples.elapsed < 10_000.0 && samples.frames.len() < 4096 {
        return;
    }
    let [median, p95, p99] = samples.percentiles();
    let worst = &samples.worst;
    info!("frame pacing: world={}x{} present={:?} shadow={} frames={} avg_fps={:.1} ms p50={median:.1} p95={p95:.1} p99={p99:.1} over50={} worst={:.1} (main_cpu_ms={} turn_deg={:.1} mesh_count_change={} weather={:?}/{:.2} fx_draws={})",
        size.x, size.y, window.present_mode, shadow.map_or(0, |s| s.0),
        samples.frames.len(), samples.frames.len() as f32 * 1000.0 / samples.elapsed,
        samples.frames.iter().filter(|&&v| v > 50.0).count(), worst.ms,
        worst.main_ms.map_or_else(|| "n/a".into(), |ms| format!("{ms:.1}")),
        worst.turn, worst.mesh_delta, worst.weather, worst.density, worst.effects);
    let last = samples.last;
    samples.reset();
    samples.last = last;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_slow_frame_keeps_its_context_across_the_percentile_sort() {
        let mut s = Samples::default();
        for ms in [16.0, 94.0, 15.0, 16.0, 17.0] {
            s.record(Peak {
                ms,
                effects: ms as usize,
                ..default()
            });
        }
        assert_eq!(s.percentiles(), [16.0, 94.0, 94.0]);
        assert_eq!(s.worst.effects, 94);
        s.reset();
        assert_eq!(s.elapsed, 0.0);
        assert!(s.frames.is_empty());
        assert_eq!(s.worst.ms, 0.0);
    }
}
