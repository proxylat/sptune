//! Real spectrum visualizer: OS monitor/loopback capture + FFT bins.
//!
//! Linux records the default sink's monitor source via PulseAudio, Windows
//! uses WASAPI loopback — either way the bars follow whatever is actually
//! playing (system audio, not Spotify specifically). Capture runs only
//! while the Music view is open; the render loop only ever reads the
//! latest smoothed snapshot.

#[cfg(any(target_os = "linux", target_os = "windows", test))]
use std::f32::consts::PI;
use std::sync::{
  atomic::{AtomicBool, Ordering},
  Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", target_os = "windows", test))]
use rustfft::{num_complex::Complex, FftPlanner};

/// Number of bars rendered.
pub const VIZ_BINS: usize = 24;
/// Number of time-domain PCM samples retained for the `Wave` oscilloscope mode.
pub const VIZ_WAVE_LEN: usize = 256;
type VizSnapshot = ([f32; VIZ_BINS], [f32; VIZ_WAVE_LEN]);
/// FFT window: 2048 mono samples at 44.1kHz (~46ms window).
#[cfg(any(target_os = "linux", target_os = "windows", test))]
const VIZ_WINDOW: usize = 2048;
/// Hop size: 512 samples (~11.6ms) for ~86 FPS low-latency updates.
#[cfg(target_os = "linux")]
const VIZ_HOP: usize = 512;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
const VIZ_RATE: f32 = 44100.0;
/// Retry capture setup at most this often while the view stays open.
const VIZ_RETRY: Duration = Duration::from_secs(5);

// Render physics: exponential body smoothing (fast attack, slow decay)
// plus ballistic peak caps (launch on rise, gravity fall, brief apex hold).
const BODY_RISE: f32 = 18.0;
const BODY_FALL: f32 = 6.5;
const CAP_LAUNCH_BASE: f32 = 0.8;
const CAP_LAUNCH_GAIN: f32 = 1.4;
const CAP_LAUNCH_MAX: f32 = 1.7;
const CAP_GRAVITY: f32 = 6.5;
const CAP_APEX_HOLD: f32 = 0.08;
const CAP_EPS: f32 = 0.01;
const WAVE_SMOOTH: f32 = 5.0;
// Winamp LED matrix: chunkier body smoothing, quantized peak caps that
// hold at the apex then fall at constant speed.
const LED_RISE: f32 = 30.0;
const LED_FALL: f32 = 10.0;
const LED_PEAK_HOLD: f32 = 0.45;
const LED_PEAK_FALL: f32 = 0.55;
/// Fallback physics step when no previous frame timestamp exists.
const DEFAULT_DT: f32 = 1.0 / 30.0;

/// Visualizer render style, cycled with the `v` key. All modes share the
/// 24-bin FFT snapshot.
/// Fixed-size beat-reactive spark particle for `VizMode::Mandala` (zero heap alloc).
#[derive(Clone, Copy, Default)]
pub struct VizSpark {
  pub x: f32,
  pub y: f32,
  pub vx: f32,
  pub vy: f32,
  pub life: f32,
}

pub const VIZ_SPARKS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VizMode {
  Bars,
  Peak,
  Mirror,
  Trace,
  Spectrum,
  Crest,
  Pulse,
  Horizon,
  Vector,
  Mandala,
  Phosphor,
  Snowflake,
  Cusp,
  Lissajous,
  Vortex,
  Torus,
  Prism,
  Fibonacci,
  Bricks,
  Columns,
  Ascii,
  Led,
  Off,
}

impl VizMode {
  pub fn name(self) -> &'static str {
    match self {
      VizMode::Bars => "Bars",
      VizMode::Peak => "Peak",
      VizMode::Mirror => "Mirror",
      VizMode::Trace => "Trace",
      VizMode::Spectrum => "Spectrum",
      VizMode::Crest => "Crest",
      VizMode::Pulse => "Pulse",
      VizMode::Horizon => "Horizon",
      VizMode::Vector => "Vector",
      VizMode::Mandala => "Mandala",
      VizMode::Phosphor => "Phosphor",
      VizMode::Snowflake => "Snowflake",
      VizMode::Cusp => "Cusp",
      VizMode::Lissajous => "Lissajous",
      VizMode::Vortex => "Vortex",
      VizMode::Torus => "Torus",
      VizMode::Prism => "Prism",
      VizMode::Fibonacci => "Fibonacci",
      VizMode::Bricks => "Bricks",
      VizMode::Columns => "Columns",
      VizMode::Ascii => "Ascii",
      VizMode::Led => "LED",
      VizMode::Off => "Off",
    }
  }

  pub fn cycle(self) -> VizMode {
    match self {
      VizMode::Bars => VizMode::Peak,
      VizMode::Peak => VizMode::Mirror,
      VizMode::Mirror => VizMode::Trace,
      VizMode::Trace => VizMode::Spectrum,
      VizMode::Spectrum => VizMode::Crest,
      VizMode::Crest => VizMode::Pulse,
      VizMode::Pulse => VizMode::Horizon,
      VizMode::Horizon => VizMode::Vector,
      VizMode::Vector => VizMode::Mandala,
      VizMode::Mandala => VizMode::Phosphor,
      VizMode::Phosphor => VizMode::Snowflake,
      VizMode::Snowflake => VizMode::Cusp,
      VizMode::Cusp => VizMode::Lissajous,
      VizMode::Lissajous => VizMode::Vortex,
      VizMode::Vortex => VizMode::Torus,
      VizMode::Torus => VizMode::Prism,
      VizMode::Prism => VizMode::Fibonacci,
      VizMode::Fibonacci => VizMode::Bricks,
      VizMode::Bricks => VizMode::Columns,
      VizMode::Columns => VizMode::Ascii,
      VizMode::Ascii => VizMode::Led,
      VizMode::Led => VizMode::Off,
      VizMode::Off => VizMode::Bars,
    }
  }

  pub fn prev(self) -> VizMode {
    match self {
      VizMode::Bars => VizMode::Off,
      VizMode::Peak => VizMode::Bars,
      VizMode::Mirror => VizMode::Peak,
      VizMode::Trace => VizMode::Mirror,
      VizMode::Spectrum => VizMode::Trace,
      VizMode::Crest => VizMode::Spectrum,
      VizMode::Pulse => VizMode::Crest,
      VizMode::Horizon => VizMode::Pulse,
      VizMode::Vector => VizMode::Horizon,
      VizMode::Mandala => VizMode::Vector,
      VizMode::Phosphor => VizMode::Mandala,
      VizMode::Snowflake => VizMode::Phosphor,
      VizMode::Cusp => VizMode::Snowflake,
      VizMode::Lissajous => VizMode::Cusp,
      VizMode::Vortex => VizMode::Lissajous,
      VizMode::Torus => VizMode::Vortex,
      VizMode::Prism => VizMode::Torus,
      VizMode::Fibonacci => VizMode::Prism,
      VizMode::Bricks => VizMode::Fibonacci,
      VizMode::Columns => VizMode::Bricks,
      VizMode::Ascii => VizMode::Columns,
      VizMode::Led => VizMode::Ascii,
      VizMode::Off => VizMode::Led,
    }
  }

  pub fn parse(s: &str) -> VizMode {
    match s.to_ascii_lowercase().as_str() {
      "peak" => VizMode::Peak,
      "mirror" => VizMode::Mirror,
      "trace" | "wave" => VizMode::Trace,
      "spectrum" => VizMode::Spectrum,
      "crest" | "ribbon" => VizMode::Crest,
      "pulse" => VizMode::Pulse,
      "horizon" => VizMode::Horizon,
      "vector" => VizMode::Vector,
      "mandala" => VizMode::Mandala,
      "phosphor" => VizMode::Phosphor,
      "snowflake" => VizMode::Snowflake,
      "cusp" | "scope" => VizMode::Cusp,
      "lissajous" => VizMode::Lissajous,
      "vortex" => VizMode::Vortex,
      "torus" => VizMode::Torus,
      "prism" => VizMode::Prism,
      "fibonacci" => VizMode::Fibonacci,
      "bricks" => VizMode::Bricks,
      "columns" => VizMode::Columns,
      "ascii" => VizMode::Ascii,
      "led" => VizMode::Led,
      "off" => VizMode::Off,
      _ => VizMode::Bars,
    }
  }
}

pub struct VizState {
  /// Latest smoothed snapshot (0.0..=1.0) for the renderer.
  pub levels: [f32; VIZ_BINS],
  /// Latest time-domain PCM waveform (-1.0..=1.0) for the `Trace` renderer.
  pub wave: [f32; VIZ_WAVE_LEN],
  /// Temporally smoothed PCM waveform for flicker-free rendering.
  wave_smooth: [f32; VIZ_WAVE_LEN],
  /// CRT animation phase, continuous monotonic time, hue cycle, onset flux & fixed-size spark pool.
  pub phase: f32,
  pub time: f64,
  pub hue: f32,
  pub flux: f32,
  pub cusp_bass_env: f32,
  pub cusp_beat_phase: f32,
  pub cusp_hue_deg: f32,
  cusp_beat_period: f32,
  cusp_since_beat: f32,
  prev_levels: [f32; VIZ_BINS],
  pub sparks: [VizSpark; VIZ_SPARKS],
  spark_cursor: usize,
  /// Active render style.
  pub mode: VizMode,
  /// Exponentially smoothed body shared by the bar modes.
  smooth: [f32; VIZ_BINS],
  /// Ballistic peak caps (Peak mode): position, velocity, apex hold left.
  cap_pos: [f32; VIZ_BINS],
  cap_vel: [f32; VIZ_BINS],
  cap_hold: [f32; VIZ_BINS],
  /// LED-matrix body + quantized peaks with timed holds.
  led_body: [f32; VIZ_BINS],
  led_peak: [f32; VIZ_BINS],
  led_hold: [f32; VIZ_BINS],
  last_tick: Option<Instant>,
  /// Capture source label for the corner debug readout (empty = none).
  pub source: String,
  worker: Option<VizWorker>,
  retry_at: Option<Instant>,
}

struct VizWorker {
  stop: Arc<AtomicBool>,
  levels: Arc<Mutex<VizSnapshot>>,
  thread: Option<JoinHandle<()>>,
  source: String,
}

impl VizState {
  pub fn new() -> Self {
    Self {
      levels: [0.0; VIZ_BINS],
      wave: [0.0; VIZ_WAVE_LEN],
      wave_smooth: [0.0; VIZ_WAVE_LEN],
      phase: 0.0,
      time: 0.0,
      hue: 0.33,
      flux: 0.0,
      cusp_bass_env: 0.0,
      cusp_beat_phase: 0.72,
      cusp_hue_deg: 320.0,
      cusp_beat_period: 0.50,
      cusp_since_beat: 0.36,
      prev_levels: [0.0; VIZ_BINS],
      sparks: [VizSpark::default(); VIZ_SPARKS],
      spark_cursor: 0,
      mode: VizMode::Bars,
      smooth: [0.0; VIZ_BINS],
      cap_pos: [0.0; VIZ_BINS],
      cap_vel: [0.0; VIZ_BINS],
      cap_hold: [0.0; VIZ_BINS],
      led_body: [0.0; VIZ_BINS],
      led_peak: [0.0; VIZ_BINS],
      led_hold: [0.0; VIZ_BINS],
      last_tick: None,
      source: String::new(),
      worker: None,
      retry_at: None,
    }
  }

  /// Switch style, dropping transient physics so the new mode starts clean.
  pub fn set_mode(&mut self, mode: VizMode) {
    self.mode = mode;
    self.smooth = [0.0; VIZ_BINS];
    self.cap_pos = [0.0; VIZ_BINS];
    self.cap_vel = [0.0; VIZ_BINS];
    self.cap_hold = [0.0; VIZ_BINS];
    self.led_body = [0.0; VIZ_BINS];
    self.led_peak = [0.0; VIZ_BINS];
    self.led_hold = [0.0; VIZ_BINS];
    self.cusp_bass_env = 0.0;
    self.cusp_beat_phase = 0.72;
    self.cusp_hue_deg = 320.0;
    self.cusp_beat_period = 0.50;
    self.cusp_since_beat = 0.36;
    self.last_tick = None;
  }

  /// Advance body smoothing, ballistic caps and LED physics by one frame.
  /// Called from the renderer; dt comes from the wall clock and is clamped
  /// so any tick cadence animates smoothly.
  pub fn tick(&mut self) {
    let now = Instant::now();
    let mut dt = self
      .last_tick
      .map(|t| (now - t).as_secs_f32())
      .unwrap_or(DEFAULT_DT);
    if dt <= 0.0 || dt > 10.0 * DEFAULT_DT {
      dt = DEFAULT_DT;
    }
    self.last_tick = Some(now);
    self.advance(dt);
  }

  /// Physics step with an explicit dt (unit-testable; `tick` supplies the
  /// wall-clock dt).
  fn advance(&mut self, dt: f32) {
    for i in 0..VIZ_BINS {
      let target = self.levels[i].clamp(0.0, 1.0);
      // Shared smoothed body (bar modes).
      let rate = if target > self.smooth[i] {
        BODY_RISE
      } else {
        BODY_FALL
      };
      self.smooth[i] += (target - self.smooth[i]) * (1.0 - (-rate * dt).exp());
      // Ballistic caps: launch when landed and the bar rises, integrate
      // gravity, hold briefly at the apex, land back on the body.
      let body = self.smooth[i];
      if self.cap_vel[i] == 0.0 && self.cap_pos[i] <= body + CAP_EPS && target > self.cap_pos[i] {
        let delta = target - self.cap_pos[i];
        self.cap_pos[i] = target;
        self.cap_vel[i] = (CAP_LAUNCH_BASE + CAP_LAUNCH_GAIN * delta).min(CAP_LAUNCH_MAX);
        self.cap_hold[i] = 0.0;
      }
      if self.cap_hold[i] > 0.0 {
        self.cap_hold[i] = (self.cap_hold[i] - dt).max(0.0);
      } else {
        let prev_vel = self.cap_vel[i];
        self.cap_pos[i] += self.cap_vel[i] * dt;
        self.cap_vel[i] -= CAP_GRAVITY * dt;
        if self.cap_pos[i] > 1.0 {
          self.cap_pos[i] = 1.0;
        }
        if prev_vel > 0.0 && self.cap_vel[i] <= 0.0 && self.cap_pos[i] > body + CAP_EPS {
          self.cap_vel[i] = 0.0;
          self.cap_hold[i] = CAP_APEX_HOLD;
        } else if self.cap_pos[i] <= body {
          self.cap_pos[i] = body;
          self.cap_vel[i] = 0.0;
          self.cap_hold[i] = 0.0;
        }
      }
      // LED matrix: snappier body, peaks snap then hold + linear fall.
      let rate = if target > self.led_body[i] {
        LED_RISE
      } else {
        LED_FALL
      };
      self.led_body[i] += (target - self.led_body[i]) * (1.0 - (-rate * dt).exp());
      if self.led_body[i] >= self.led_peak[i] {
        self.led_peak[i] = self.led_body[i];
        self.led_hold[i] = LED_PEAK_HOLD;
      } else if self.led_hold[i] > 0.0 {
        self.led_hold[i] = (self.led_hold[i] - dt).max(0.0);
      } else {
        self.led_peak[i] = self.led_body[i].max(self.led_peak[i] - LED_PEAK_FALL * dt);
      }
    }
    let w_alpha = 1.0 - (-WAVE_SMOOTH * dt).exp();
    for i in 0..VIZ_WAVE_LEN {
      self.wave_smooth[i] += (self.wave[i] - self.wave_smooth[i]) * w_alpha;
    }
    if matches!(
      self.mode,
      VizMode::Vector
        | VizMode::Mandala
        | VizMode::Phosphor
        | VizMode::Snowflake
        | VizMode::Cusp
        | VizMode::Lissajous
        | VizMode::Vortex
        | VizMode::Torus
        | VizMode::Prism
        | VizMode::Fibonacci
    ) {
      let mut flux = 0.0f32;
      for i in 0..VIZ_BINS {
        let d = self.levels[i] - self.prev_levels[i];
        if d > 0.0 {
          flux += d;
        }
        self.prev_levels[i] = self.levels[i];
      }
      self.flux = (flux / 4.0).clamp(0.0, 1.5);
      let bass = (self.smooth[0] + self.smooth[1] + self.smooth[2] + self.smooth[3]) * 0.25;
      let phase_step = dt * (0.65 + bass * 1.4 + self.flux * 0.9);
      self.phase = (self.phase + phase_step) % std::f32::consts::TAU;
      self.time += phase_step as f64;
      self.hue = (self.hue + dt * (0.06 + bass * 0.08)) % 1.0;

      if self.mode == VizMode::Cusp {
        let target_env = (0.60 * bass + 0.40 * self.flux.min(1.0)).clamp(0.0, 1.0);
        if target_env > self.cusp_bass_env {
          self.cusp_bass_env += 0.65 * (target_env - self.cusp_bass_env);
        } else {
          self.cusp_bass_env = self.cusp_bass_env * 0.82 + 0.18 * target_env;
        }
        self.cusp_since_beat += dt;
        let strong_onset = self.flux > 0.14 && self.cusp_since_beat >= 0.26;
        let periodic_beat = bass > 0.25 && self.cusp_since_beat >= self.cusp_beat_period;
        if strong_onset {
          self.cusp_beat_period = self.cusp_since_beat.clamp(0.32, 0.90);
          self.cusp_since_beat = 0.0;
          self.cusp_beat_phase = 0.0;
        } else if periodic_beat {
          self.cusp_since_beat = 0.0;
          self.cusp_beat_phase = 0.0;
        } else {
          self.cusp_beat_phase = (self.cusp_since_beat / self.cusp_beat_period).min(0.999);
        }
        let sweep = 0.5 - 0.5 * (self.time * 0.18).cos() as f32;
        self.cusp_hue_deg = 320.0 - 170.0 * sweep;
      }

      if self.mode == VizMode::Mandala {
        for sp in &mut self.sparks {
          if sp.life > 0.0 {
            sp.x += sp.vx * dt;
            sp.y += sp.vy * dt;
            sp.vx *= 0.94;
            sp.vy *= 0.94;
            sp.life = (sp.life - dt * 1.6).max(0.0);
          }
        }
        if self.flux > 0.28 {
          for k in 0..6 {
            let angle = self.phase + (k as f32) * (std::f32::consts::TAU / 6.0);
            let speed = 0.45 + bass * 0.9;
            let slot = &mut self.sparks[self.spark_cursor % VIZ_SPARKS];
            *slot = VizSpark {
              x: angle.cos() * 0.35,
              y: angle.sin() * 0.35,
              vx: angle.cos() * speed,
              vy: angle.sin() * speed,
              life: 1.0,
            };
            self.spark_cursor = self.spark_cursor.wrapping_add(1);
          }
        }
      }
    }
  }

  pub fn wave_smooth(&self) -> &[f32; VIZ_WAVE_LEN] {
    &self.wave_smooth
  }

  /// Smoothed body value for bin `i`.
  pub fn smooth(&self, i: usize) -> f32 {
    self.smooth[i]
  }

  /// Ballistic cap position for bin `i`.
  pub fn cap(&self, i: usize) -> f32 {
    self.cap_pos[i]
  }

  /// LED body / peak pair for bin `i`.
  pub fn led(&self, i: usize) -> (f32, f32) {
    (self.led_body[i], self.led_peak[i])
  }

  /// Start capture if needed and refresh the snapshot. Cheap: one lock;
  /// a failed setup retries at most every few seconds.
  pub fn poll(&mut self) {
    // Reap a finished worker so a silently died thread respawns (with
    // backoff, not a hot loop).
    if let Some(w) = &self.worker {
      let dead = w.thread.as_ref().is_some_and(|t| t.is_finished());
      if dead {
        if let Some(mut w) = self.worker.take() {
          if let Some(t) = w.thread.take() {
            let _ = t.join();
          }
        }
        self.retry_at = Some(Instant::now() + VIZ_RETRY);
      }
    }
    if self.worker.is_none() && self.retry_at.is_none_or(|t| Instant::now() >= t) {
      match VizWorker::spawn() {
        Some(w) => self.worker = Some(w),
        None => self.retry_at = Some(Instant::now() + VIZ_RETRY),
      }
    }
    if let Some(w) = &self.worker {
      self.source = w.source.clone();
      if let Ok(snap) = w.levels.lock() {
        self.levels = snap.0;
        self.wave = snap.1;
      }
    } else {
      self.source.clear();
    }
  }

  /// Stop capture (Music view left). The thread exits on its next chunk.
  pub fn stop(&mut self) {
    if let Some(mut w) = self.worker.take() {
      w.stop.store(true, Ordering::Relaxed);
      if let Some(t) = w.thread.take() {
        let _ = t.join();
      }
      self.levels = [0.0; VIZ_BINS];
      self.set_mode(self.mode);
      self.source.clear();
    }
    self.retry_at = None;
  }
}

impl Default for VizState {
  fn default() -> Self {
    Self::new()
  }
}

impl VizWorker {
  fn spawn() -> Option<Self> {
    #[cfg(target_os = "linux")]
    return Self::spawn_linux();
    #[cfg(target_os = "windows")]
    return Self::spawn_windows();
    #[cfg(target_os = "macos")]
    return Self::spawn_macos();
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    return None;
  }

  /// macOS 14.2+ CoreAudio process tap entry point (zero-warning hook for
  /// `macos-latest` CI; full `AudioHardwareCreateProcessTap` FFI requires
  /// macOS 14.2+ hardware).
  #[cfg(target_os = "macos")]
  fn spawn_macos() -> Option<Self> {
    None
  }

  #[cfg(target_os = "linux")]
  fn spawn_linux() -> Option<Self> {
    use libpulse_binding::{
      channelmap::Map as ChanMap,
      def::BufferAttr,
      sample::{Format, Spec},
      stream::Direction,
    };
    use libpulse_simple_binding::Simple;

    let spec = Spec {
      format: Format::S16le,
      rate: VIZ_RATE as u32,
      channels: 1,
    };
    let attr = BufferAttr {
      maxlength: (VIZ_HOP * 2 * 4) as u32,
      tlength: u32::MAX,
      prebuf: u32::MAX,
      minreq: u32::MAX,
      fragsize: (VIZ_HOP * 2) as u32,
    };
    let mut monitor = "@DEFAULT_MONITOR@".to_string();
    let simple = match Simple::new(
      None,
      "sptune",
      Direction::Record,
      Some(&monitor),
      "visualizer",
      &spec,
      None::<&ChanMap>,
      Some(&attr),
    ) {
      Ok(s) => s,
      Err(_) => {
        monitor = monitor_source()?;
        Simple::new(
          None,
          "sptune",
          Direction::Record,
          Some(&monitor),
          "visualizer",
          &spec,
          None::<&ChanMap>,
          Some(&attr),
        )
        .ok()?
      }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let levels = Arc::new(Mutex::new(([0.0; VIZ_BINS], [0.0; VIZ_WAVE_LEN])));
    let thread = std::thread::Builder::new()
      .name("sptune-viz".into())
      .spawn({
        let stop = Arc::clone(&stop);
        let levels = Arc::clone(&levels);
        move || capture_loop(simple, stop, levels)
      })
      .ok()?;
    Some(Self {
      stop,
      levels,
      thread: Some(thread),
      source: monitor,
    })
  }

  /// WASAPI loopback on the default render endpoint (system audio).
  /// Render endpoint + Capture direction + Shared = LOOPBACK flag inside
  /// `initialize_client`; autoconvert yields f32 stereo at 44.1kHz.
  /// COM/WASAPI handles are `!Send`, so initialization runs on the capture thread.
  #[cfg(target_os = "windows")]
  fn spawn_windows() -> Option<Self> {
    use wasapi::*;

    let stop = Arc::new(AtomicBool::new(false));
    let levels = Arc::new(Mutex::new(([0.0; VIZ_BINS], [0.0; VIZ_WAVE_LEN])));
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);
    let thread = std::thread::Builder::new()
      .name("sptune-viz".into())
      .spawn({
        let stop = Arc::clone(&stop);
        let levels = Arc::clone(&levels);
        move || {
          let init = || -> Option<(AudioClient, AudioCaptureClient)> {
            initialize_mta().ok().ok()?;
            let enumerator = DeviceEnumerator::new().ok()?;
            let device = enumerator.get_default_device(Direction::Render).ok()?;
            let mut audio_client = device.get_iaudioclient().ok()?;
            let format = WaveFormat::new(32, 32, SampleType::Float, VIZ_RATE as usize, 2, None);
            let (_, min_period) = audio_client.get_device_period().ok()?;
            audio_client
              .initialize_client(
                &format,
                Direction::Capture,
                StreamMode::PollingShared {
                  autoconvert: true,
                  buffer_duration_hns: min_period,
                },
                None,
              )
              .ok()?;
            let capture = audio_client.get_audiocaptureclient().ok()?;
            audio_client.start_stream().ok()?;
            Some((audio_client, capture))
          };
          match init() {
            Some((audio_client, capture)) => {
              let _ = ready_tx.send(true);
              capture_loop_windows(audio_client, capture, stop, levels);
            }
            None => {
              let _ = ready_tx.send(false);
            }
          }
        }
      })
      .ok()?;
    if ready_rx.recv().ok() != Some(true) {
      let _ = thread.join();
      return None;
    }
    Some(Self {
      stop,
      levels,
      thread: Some(thread),
      source: "loopback".into(),
    })
  }
}

/// Read chunks, FFT, fold into log-spaced bins with peak-decay smoothing.
#[cfg(target_os = "linux")]
fn capture_loop(
  simple: libpulse_simple_binding::Simple,
  stop: Arc<AtomicBool>,
  levels: Arc<Mutex<VizSnapshot>>,
) {
  let mut planner = FftPlanner::<f32>::new();
  let fft = planner.plan_fft_forward(VIZ_WINDOW);
  let hann: Vec<f32> = (0..VIZ_WINDOW)
    .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / VIZ_WINDOW as f32).cos()))
    .collect();
  let mut samples = vec![0.0f32; VIZ_WINDOW];
  let mut buf = vec![Complex::new(0.0, 0.0); VIZ_WINDOW];
  let mut raw = vec![0u8; VIZ_HOP * 2];
  let mut peaks = [0.0f32; VIZ_BINS];
  let mut agc_peak = 0.06f32;
  let mut errs = 0u32;
  while !stop.load(Ordering::Relaxed) {
    if simple.read(&mut raw).is_err() {
      // Transient underruns happen; only give up after a sustained failure
      // so one hiccup no longer kills the bars forever.
      errs += 1;
      if errs > 50 {
        break;
      }
      std::thread::sleep(Duration::from_millis(10));
      continue;
    }
    errs = 0;
    samples.copy_within(VIZ_HOP.., 0);
    let dst = &mut samples[VIZ_WINDOW - VIZ_HOP..];
    for (i, s) in raw.as_chunks::<2>().0.iter().enumerate() {
      dst[i] = i16::from_le_bytes(*s) as f32 / 32768.0;
    }
    for i in 0..VIZ_WINDOW {
      buf[i] = Complex::new(samples[i] * hann[i], 0.0);
    }
    let snapshot = analyze(&mut buf, &fft, &mut peaks, &mut agc_peak);
    let wave_snap = trigger_wave(&samples);
    if let Ok(mut l) = levels.lock() {
      *l = (snapshot, wave_snap);
    }
  }
  // Whatever ended the loop, don't leave stale levels behind.
  if let Ok(mut l) = levels.lock() {
    *l = ([0.0; VIZ_BINS], [0.0; VIZ_WAVE_LEN]);
  }
}

/// Low-pass-filtered rising zero-crossing trigger + peak normalization for a
/// steady PCM `Trace` (locks onto bass fundamental rather than hi-hat noise).
#[cfg(any(target_os = "linux", test))]
fn trigger_wave(samples: &[f32]) -> [f32; VIZ_WAVE_LEN] {
  let mut out = [0.0f32; VIZ_WAVE_LEN];
  if samples.len() < VIZ_WAVE_LEN + 8 {
    return out;
  }
  let half = samples.len() / 2;
  // 8-tap moving average for trigger detection only so polyphonic treble noise
  // doesn't cause the phase lock to jump every frame.
  let lp = |i: usize| -> f32 {
    let mut sum = 0.0f32;
    for k in 0..8 {
      sum += samples[i + k];
    }
    sum * 0.125
  };
  let start = (1..half.saturating_sub(8))
    .find(|&i| lp(i - 1) <= 0.0 && lp(i) > 0.0)
    .unwrap_or(0);
  let slice = &samples[start..];
  let gain = slice
    .iter()
    .map(|s| s.abs())
    .fold(0.0f32, f32::max)
    .max(0.05);
  let span = slice.len().min(half);
  for (i, slot) in out.iter_mut().enumerate() {
    let idx = i * span / VIZ_WAVE_LEN;
    *slot = (slice[idx] / gain).clamp(-1.0, 1.0);
  }
  out
}

/// Windowed time-domain samples in, smoothed 0.0..=1.0 bin levels out.
/// Pure DSP shared by the Linux and Windows capture backends (unit-tested below).
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn analyze(
  buf: &mut [Complex<f32>],
  fft: &std::sync::Arc<dyn rustfft::Fft<f32>>,
  peaks: &mut [f32; VIZ_BINS],
  agc_peak: &mut f32,
) -> [f32; VIZ_BINS] {
  // Log-spaced bins, 30Hz..16kHz with perceptual treble tilt + rolling
  // AGC peak so beats punch and quiet passages drop naturally while
  // silence remains strictly 0.0.
  fft.process(buf);
  let mut raw = [0.0f32; VIZ_BINS];
  let mut frame_max = 0.0f32;
  for (b, slot) in raw.iter_mut().enumerate() {
    let lo_f = freq_bin(b);
    let hi_f = freq_bin(b + 1);
    let lo = lo_f.floor() as usize;
    let hi = hi_f.floor() as usize;
    let mag: f32 = if hi > lo {
      let mut m = 0.0f32;
      for c in &buf[lo..hi.min(VIZ_WINDOW / 2 + 1)] {
        m = m.max(c.norm());
      }
      m
    } else {
      // Sub-bin bass bands (< 1 FFT bin wide) interpolate between adjacent
      // FFT bins instead of slicing an empty `&buf[k..k]`.
      let a = buf[lo].norm();
      let c = buf[(lo + 1).min(VIZ_WINDOW / 2)].norm();
      let frac = (0.5 * (lo_f + hi_f) - lo as f32).clamp(0.0, 1.0);
      a + (c - a) * frac
    };
    // Gentle treble tilt (+160% at top bin) counters natural pink-noise rolloff.
    let tilt = 1.0 + 1.6 * (b as f32 / VIZ_BINS as f32);
    let v = (mag / (VIZ_WINDOW as f32 * 0.25)) * tilt;
    *slot = v;
    frame_max = frame_max.max(v);
  }
  *agc_peak = if frame_max > *agc_peak {
    *agc_peak + (frame_max - *agc_peak) * 0.35
  } else {
    (*agc_peak * 0.992).max(0.06)
  };
  let mut snapshot = [0.0f32; VIZ_BINS];
  let ref_ceiling = (*agc_peak).max(0.06);
  for (b, level) in snapshot.iter_mut().enumerate() {
    let target = if raw[b] <= 2e-4 {
      0.0
    } else {
      (raw[b] / ref_ceiling).powf(0.65).min(1.0)
    };
    if target > peaks[b] {
      peaks[b] = target;
    } else {
      peaks[b] = (peaks[b] - 0.025).max(target).max(0.0);
    }
    *level = peaks[b];
  }
  snapshot
}

/// Fractional FFT bin index for log band `b` (0..=VIZ_BINS), clamped above DC.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn freq_bin(b: usize) -> f32 {
  (30.0f32 * (16000.0f32 / 30.0f32).powf(b as f32 / VIZ_BINS as f32) * VIZ_WINDOW as f32 / VIZ_RATE)
    .clamp(1.0, (VIZ_WINDOW / 2) as f32)
}

/// WASAPI loopback reader: stereo f32 frames → mono → shared `analyze`.
/// `audio_client` is only held to stop the stream on exit.
#[cfg(target_os = "windows")]
fn capture_loop_windows(
  audio_client: wasapi::AudioClient,
  capture: wasapi::AudioCaptureClient,
  stop: Arc<AtomicBool>,
  levels: Arc<Mutex<VizSnapshot>>,
) {
  use std::collections::VecDeque;

  let mut planner = FftPlanner::<f32>::new();
  let fft = planner.plan_fft_forward(VIZ_WINDOW);
  let hann: Vec<f32> = (0..VIZ_WINDOW)
    .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / VIZ_WINDOW as f32).cos()))
    .collect();
  let mut buf = vec![Complex::new(0.0, 0.0); VIZ_WINDOW];
  let mut peaks = [0.0f32; VIZ_BINS];
  let mut agc_peak = 0.06f32;
  // f32 stereo frames: 8 bytes each.
  let mut queue: VecDeque<u8> = VecDeque::with_capacity(VIZ_WINDOW * 8 * 4);
  while !stop.load(Ordering::Relaxed) {
    if capture.read_from_device_to_deque(&mut queue).is_err() {
      break;
    }
    if queue.len() < VIZ_WINDOW * 8 {
      std::thread::sleep(Duration::from_millis(10));
      continue;
    }
    // Drain::as_slice doesn't exist; linearize first, then drain.
    let contig = queue.make_contiguous();
    let mut wave_snap = [0.0f32; VIZ_WAVE_LEN];
    let stride = VIZ_WINDOW / VIZ_WAVE_LEN;
    for (i, frame) in contig[..VIZ_WINDOW * 8]
      .as_chunks::<8>()
      .0
      .iter()
      .enumerate()
    {
      // Left channel only; loopback is system audio, mono is enough to see.
      let v = f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
      if i % stride == 0 && i / stride < VIZ_WAVE_LEN {
        wave_snap[i / stride] = v;
      }
      buf[i] = Complex::new(v * hann[i], 0.0);
    }
    queue.drain(..VIZ_WINDOW * 8);
    let snapshot = analyze(&mut buf, &fft, &mut peaks, &mut agc_peak);
    if let Ok(mut l) = levels.lock() {
      *l = (snapshot, wave_snap);
    }
  }
  let _ = audio_client.stop_stream();
}

/// Default sink's monitor source name, via one-shot introspection.
#[cfg(target_os = "linux")]
fn monitor_source() -> Option<String> {
  use libpulse_binding::callbacks::ListResult;
  use libpulse_binding::context::introspect::SinkInfo;
  use libpulse_binding::context::{introspect::ServerInfo, Context, FlagSet, State as CtxState};
  use libpulse_binding::mainloop::standard::{IterateResult, Mainloop};
  use libpulse_binding::operation::State as OpState;
  use std::cell::RefCell;
  use std::rc::Rc;

  let mut ml = Mainloop::new()?;
  let mut ctx = Context::new(&ml, "sptune-viz")?;
  ctx.connect(None, FlagSet::NOFLAGS, None).ok()?;
  loop {
    match ml.iterate(true) {
      IterateResult::Quit(_) | IterateResult::Err(_) => return None,
      _ => {}
    }
    match ctx.get_state() {
      CtxState::Ready => break,
      CtxState::Failed | CtxState::Terminated => return None,
      _ => {}
    }
  }
  let intro = ctx.introspect();
  let sink_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
  let op = intro.get_server_info({
    let sink_name = Rc::clone(&sink_name);
    move |info: &ServerInfo| {
      *sink_name.borrow_mut() = info.default_sink_name.as_ref().map(|s| s.to_string());
    }
  });
  loop {
    match ml.iterate(true) {
      IterateResult::Quit(_) | IterateResult::Err(_) => return None,
      _ => {}
    }
    if op.get_state() != OpState::Running {
      break;
    }
  }
  drop(op);
  let sink_name = sink_name.borrow().clone()?;
  let monitor: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
  let op = intro.get_sink_info_by_name(&sink_name, {
    let monitor = Rc::clone(&monitor);
    move |r: ListResult<&SinkInfo>| {
      if let ListResult::Item(info) = r {
        *monitor.borrow_mut() = info.monitor_source_name.as_ref().map(|s| s.to_string());
      }
    }
  });
  loop {
    match ml.iterate(true) {
      IterateResult::Quit(_) | IterateResult::Err(_) => return None,
      _ => {}
    }
    if op.get_state() != OpState::Running {
      break;
    }
  }
  drop(op);
  let out = monitor.borrow().as_ref().cloned();
  out
}

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod tests {
  use super::*;

  /// Synthetic 440Hz sine must land in the bin whose edges contain it.
  #[test]
  fn sine_440_peaks_in_expected_bin() {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(VIZ_WINDOW);
    let mut buf: Vec<Complex<f32>> = (0..VIZ_WINDOW)
      .map(|i| {
        let t = i as f32 / VIZ_RATE;
        let v = (2.0 * PI * 440.0 * t).sin();
        let hann = 0.5 * (1.0 - (2.0 * PI * i as f32 / VIZ_WINDOW as f32).cos());
        Complex::new(v * hann, 0.0)
      })
      .collect();
    let mut peaks = [0.0f32; VIZ_BINS];
    let mut agc = 0.06f32;
    let levels = analyze(&mut buf, &fft, &mut peaks, &mut agc);
    // Bin containing 440Hz: 24*ln(440/30)/ln(16000/30) ≈ 10.3 → bin 10.
    let hot = levels
      .iter()
      .enumerate()
      .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
      .unwrap()
      .0;
    assert_eq!(hot, 10, "440Hz landed in bin {hot}, levels: {levels:?}");
    assert!(levels[10] > 0.5, "bin 10 too quiet: {:?}", levels);
  }

  #[test]
  fn bass_60hz_has_no_dead_bins() {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(VIZ_WINDOW);
    let mut buf: Vec<Complex<f32>> = (0..VIZ_WINDOW)
      .map(|i| {
        let t = i as f32 / VIZ_RATE;
        let v = (2.0 * PI * 60.0 * t).sin();
        let hann = 0.5 * (1.0 - (2.0 * PI * i as f32 / VIZ_WINDOW as f32).cos());
        Complex::new(v * hann, 0.0)
      })
      .collect();
    let mut peaks = [0.0f32; VIZ_BINS];
    let mut agc = 0.06f32;
    let levels = analyze(&mut buf, &fft, &mut peaks, &mut agc);
    assert!(
      levels[..4].iter().all(|&l| l > 0.1),
      "dead bass bin in 0..4: {:?}",
      &levels[..6]
    );
  }

  #[test]
  fn silence_stays_zero() {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(VIZ_WINDOW);
    let mut buf = vec![Complex::new(0.0, 0.0); VIZ_WINDOW];
    let mut peaks = [0.0f32; VIZ_BINS];
    let mut agc = 0.06f32;
    let levels = analyze(&mut buf, &fft, &mut peaks, &mut agc);
    assert!(levels.iter().all(|&l| l == 0.0));
  }

  #[test]
  fn mode_cycle_covers_all_names() {
    let mut m = VizMode::Bars;
    let mut seen = vec![m.name()];
    for _ in 0..22 {
      let prev = m;
      m = m.cycle();
      assert_eq!(m.prev(), prev);
      seen.push(m.name());
    }
    assert_eq!(
      seen,
      vec![
        "Bars", "Peak", "Mirror", "Trace", "Spectrum", "Crest", "Pulse", "Horizon", "Vector",
        "Mandala", "Phosphor", "Snowflake", "Cusp", "Lissajous", "Vortex", "Torus", "Prism",
        "Fibonacci", "Bricks", "Columns", "Ascii", "LED", "Off",
      ]
    );
    assert_eq!(m.cycle(), VizMode::Bars);
    assert_eq!(VizMode::Bars.prev(), VizMode::Off);
  }

  #[test]
  fn mode_from_str_falls_back_to_bars() {
    assert_eq!(VizMode::parse("LED"), VizMode::Led);
    assert_eq!(VizMode::parse("spectrum"), VizMode::Spectrum);
    assert_eq!(VizMode::parse("crest"), VizMode::Crest);
    assert_eq!(VizMode::parse("pulse"), VizMode::Pulse);
    assert_eq!(VizMode::parse("horizon"), VizMode::Horizon);
    assert_eq!(VizMode::parse("snowflake"), VizMode::Snowflake);
    assert_eq!(VizMode::parse("cusp"), VizMode::Cusp);
    assert_eq!(VizMode::parse("nonsense"), VizMode::Bars);
  }

  #[test]
  fn tick_smooths_body_and_launches_caps() {
    let mut viz = VizState::new();
    viz.levels = [0.9; VIZ_BINS];
    viz.advance(1.0 / 30.0);
    // Smooth attack moves the body steadily in one 33ms frame.
    assert!(viz.smooth(0) > 0.35, "body too slow: {}", viz.smooth(0));
    // A landed cap launches upward off a rising bar.
    assert!(viz.cap(0) >= 0.9, "cap didn't launch: {}", viz.cap(0));
    // Silence decays the body back down.
    viz.levels = [0.0; VIZ_BINS];
    for _ in 0..120 {
      viz.advance(1.0 / 30.0);
    }
    assert!(viz.smooth(0) < 0.05, "body stuck: {}", viz.smooth(0));
  }

  #[test]
  fn led_peak_holds_then_falls() {
    let mut viz = VizState::new();
    viz.levels = [0.8; VIZ_BINS];
    viz.advance(1.0 / 30.0);
    let (_, peak) = viz.led(0);
    assert!(peak >= 0.5, "led peak never rose: {peak}");
    viz.levels = [0.0; VIZ_BINS];
    // Hold (0.45s) keeps the peak pinned for the first 10 frames...
    for _ in 0..10 {
      viz.advance(1.0 / 30.0);
    }
    let (_, held) = viz.led(0);
    assert!(held > 0.3, "led peak fell during hold: {held}");
    // After the 0.45s hold window expires, the peak must fall back down.
    for _ in 0..45 {
      viz.advance(1.0 / 30.0);
    }
    let (_, fallen) = viz.led(0);
    assert!(
      fallen < held && fallen < 0.1,
      "led peak never fell after hold: held={held}, fallen={fallen}"
    );
  }

  /// Live end-to-end proof (needs a real monitor source + an audible
  /// tone playing, e.g. `pw-play tone440.wav`): run with
  /// `cargo test -- --ignored live_monitor`. Hardware-dependent, so it
  /// never runs in CI — but it exercises the real capture path.
  #[test]
  #[ignore]
  fn live_monitor_reacts_to_tone() {
    let mut viz = VizState::new();
    let start = std::time::Instant::now();
    let mut hot = 0.0f32;
    while start.elapsed() < Duration::from_secs(4) {
      viz.poll();
      hot = hot.max(viz.levels[10]);
      std::thread::sleep(Duration::from_millis(100));
    }
    viz.stop();
    assert!(hot > 0.2, "bin 10 never went hot during 440Hz tone: {hot}");
  }

  #[test]
  fn monotonic_time_never_wraps_and_cusp_beat_phase_resets_on_beat() {
    let mut viz = VizState::new();
    viz.set_mode(VizMode::Cusp);
    let mut prev_t = viz.time;
    for _ in 0..400 {
      viz.levels = [0.2; VIZ_BINS];
      viz.advance(1.0 / 30.0);
      assert!(viz.time > prev_t, "time did not advance monotonically");
      prev_t = viz.time;
    }
    assert!(viz.time > std::f64::consts::TAU);
    assert!(viz.cusp_beat_phase > 0.5);

    // Simulate a sharp beat onset.
    viz.levels = [0.95; VIZ_BINS];
    viz.advance(1.0 / 30.0);
    assert_eq!(viz.cusp_beat_phase, 0.0);
    assert!(viz.cusp_bass_env > 0.4);
  }
}
