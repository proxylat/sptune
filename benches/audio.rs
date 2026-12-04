use criterion::{criterion_group, criterion_main, Criterion};
use rustfft::{num_complex::Complex, FftPlanner};
use sptune::visualizer::{VizMode, VizState, VIZ_BINS};
use std::f32::consts::PI;
use std::hint::black_box;
use std::time::Duration;

const WINDOW: usize = 2048;
const SAMPLE_RATE: f32 = 44_100.0;

fn hann_window() -> Vec<f32> {
  (0..WINDOW)
    .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (WINDOW - 1) as f32).cos()))
    .collect()
}

fn sine_samples(freq_hz: f32) -> Vec<f32> {
  (0..WINDOW)
    .map(|i| (2.0 * PI * freq_hz * i as f32 / SAMPLE_RATE).sin())
    .collect()
}

fn compute_bins(
  fft: &dyn rustfft::Fft<f32>,
  hann: &[f32],
  samples: &[f32],
  buf: &mut [Complex<f32>],
) -> [f32; VIZ_BINS] {
  for i in 0..WINDOW {
    buf[i] = Complex::new(samples[i] * hann[i], 0.0);
  }
  fft.process(buf);

  let mut bins = [0.0f32; VIZ_BINS];
  let half = WINDOW / 2;
  let min_f = 40.0f32;
  let max_f = 16_000.0f32;
  for (b, slot) in bins.iter_mut().enumerate() {
    let f0 = min_f * (max_f / min_f).powf(b as f32 / VIZ_BINS as f32);
    let f1 = min_f * (max_f / min_f).powf((b + 1) as f32 / VIZ_BINS as f32);
    let k0 = ((f0 * WINDOW as f32 / SAMPLE_RATE).floor() as usize).clamp(1, half - 1);
    let k1 = ((f1 * WINDOW as f32 / SAMPLE_RATE).ceil() as usize).clamp(k0 + 1, half);
    let mut peak = 0.0f32;
    for c in &buf[k0..k1] {
      let mag = c.norm() / (WINDOW as f32 * 0.5);
      if mag > peak {
        peak = mag;
      }
    }
    *slot = peak.clamp(0.0, 1.0);
  }
  bins
}

/// Deterministic spectral quality invariants: runs before benchmarking so any
/// DSP/FFT quality regression fails the gate immediately.
fn verify_spectral_quality(fft: &dyn rustfft::Fft<f32>, hann: &[f32]) {
  let mut buf = vec![Complex::new(0.0f32, 0.0); WINDOW];

  // 1. Silence floor: must be exact 0.0 with no NaN/Inf.
  let silence = vec![0.0f32; WINDOW];
  let s_bins = compute_bins(fft, hann, &silence, &mut buf);
  assert!(
    s_bins.iter().all(|&v| v == 0.0 && v.is_finite()),
    "audio quality failure: silence produced non-zero or non-finite bin"
  );

  // 2. Pure sine-wave frequency accuracy: peak bin must rise monotonically with frequency.
  let mut peaks = [0usize; 3];
  for (idx, freq) in [440.0f32, 1_000.0, 8_000.0].iter().enumerate() {
    let sig = sine_samples(*freq);
    let bins = compute_bins(fft, hann, &sig, &mut buf);
    let (peak_bin, &peak_val) = bins
      .iter()
      .enumerate()
      .max_by(|a, b| a.1.total_cmp(b.1))
      .unwrap();
    assert!(
      peak_val > 0.25 && peak_val.is_finite(),
      "audio quality failure: {freq} Hz sine peak too weak ({peak_val})"
    );
    peaks[idx] = peak_bin;
  }
  assert!(
    peaks[0] < peaks[1] && peaks[1] < peaks[2],
    "audio quality failure: non-monotonic frequency bins {peaks:?}"
  );

  // 3. Clipped full-scale signal: all bins must stay finite and bounded in [0.0, 1.0].
  let clipped = vec![1.0f32; WINDOW];
  let c_bins = compute_bins(fft, hann, &clipped, &mut buf);
  assert!(
    c_bins
      .iter()
      .all(|&v| (0.0..=1.0).contains(&v) && v.is_finite()),
    "audio quality failure: clipped signal out of [0, 1]"
  );
}

fn quick() -> bool {
  std::env::var("SPTUNE_BENCH_QUICK").is_ok()
}

fn bench_audio(c: &mut Criterion) {
  let mut planner = FftPlanner::<f32>::new();
  let fft = planner.plan_fft_forward(WINDOW);
  let hann = hann_window();
  verify_spectral_quality(fft.as_ref(), &hann);

  let mut group = c.benchmark_group("audio");
  if quick() {
    group.measurement_time(Duration::from_secs(1));
    group.warm_up_time(Duration::from_millis(200));
  }

  let samples = sine_samples(1_000.0);
  let mut buf = vec![Complex::new(0.0f32, 0.0); WINDOW];
  group.bench_function("fft_2048_24bins", |b| {
    b.iter(|| {
      let bins = compute_bins(fft.as_ref(), &hann, black_box(&samples), &mut buf);
      black_box(bins);
    });
  });

  let mut viz = VizState::new();
  viz.set_mode(VizMode::Bars);
  group.bench_function("viz_physics_tick", |b| {
    b.iter(|| {
      viz.tick();
      black_box(viz.smooth(0));
    });
  });

  group.finish();
}

criterion_group!(benches, bench_audio);
criterion_main!(benches);
