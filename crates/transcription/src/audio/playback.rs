use super::open;
use anyhow::{Context, Result, anyhow};
use rodio::{
    DeviceSinkBuilder, MixerDeviceSink, Player as TrackPlayer, Source,
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
    mixer::Mixer,
};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod stretch;
pub use stretch::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED, PLAYBACK_SPEED_STEP};
use stretch::{StretchControl, TimeStretch, clamp_speed};

const DEVICE_CHECK_INTERVAL: Duration = Duration::from_millis(250);
const RECOVERY_RETRY_INTERVAL: Duration = Duration::from_millis(100);
const RECOVERY_TIMEOUT: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchReason {
    DefaultDeviceChanged,
    StreamRecovered,
}

#[derive(Debug)]
pub enum OutputSync {
    Unchanged,
    Switched { reason: SwitchReason },
    Recovering,
    SwitchDeferred(anyhow::Error),
    Lost(anyhow::Error),
}

struct StreamHealth {
    failed: AtomicBool,
    error: Mutex<Option<String>>,
}

impl StreamHealth {
    fn new() -> Self {
        Self {
            failed: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }

    fn mark_failed(&self, message: String) {
        if let Ok(mut slot) = self.error.lock()
            && slot.is_none()
        {
            *slot = Some(message);
        }
        self.failed.store(true, Ordering::Release);
    }

    fn is_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    fn error_message(&self) -> Option<String> {
        self.error.lock().ok().and_then(|slot| slot.clone())
    }
}

trait OutputStreamHandle {
    fn mixer(&self) -> &Mixer;
}

impl OutputStreamHandle for MixerDeviceSink {
    fn mixer(&self) -> &Mixer {
        Self::mixer(self)
    }
}

trait OutputBackend {
    type Device: Clone;
    type DeviceId: Clone + PartialEq;
    type Stream: OutputStreamHandle;

    fn default_output_device(&self) -> Option<Self::Device>;
    fn device_id(&self, device: &Self::Device) -> Self::DeviceId;
    fn open_device(
        &self,
        device: &Self::Device,
        health: Arc<StreamHealth>,
    ) -> Result<Self::Stream>;
}

struct SystemOutput;

impl OutputBackend for SystemOutput {
    type Device = cpal::Device;
    type DeviceId = Option<cpal::DeviceId>;
    type Stream = MixerDeviceSink;

    fn default_output_device(&self) -> Option<Self::Device> {
        cpal::default_host().default_output_device()
    }

    fn device_id(&self, device: &Self::Device) -> Self::DeviceId {
        device.id().ok()
    }

    fn open_device(
        &self,
        device: &Self::Device,
        health: Arc<StreamHealth>,
    ) -> Result<Self::Stream> {
        let mut stream = DeviceSinkBuilder::from_device(device.clone())
            .context("Failed to configure audio output device")?
            .with_error_callback(move |err| health.mark_failed(err.to_string()))
            .open_sink_or_fallback()
            .context("Failed to open audio output stream")?;
        stream.log_on_drop(false);
        Ok(stream)
    }
}

struct ActiveStream<S, D> {
    stream: S,
    device: D,
    health: Arc<StreamHealth>,
}

struct RecoveryState {
    deadline: Instant,
    next_retry_at: Instant,
}

struct PlaybackEngine<B: OutputBackend> {
    backend: B,
    output: ActiveStream<B::Stream, B::DeviceId>,
    sink: TrackPlayer,
    offset: Duration,
    speed: f32,
    stretch: Arc<StretchControl>,
    last_device_check: Instant,
    failed_switch_target: Option<B::DeviceId>,
    recovery: Option<RecoveryState>,
}

impl<B: OutputBackend> PlaybackEngine<B> {
    fn new_at(backend: B, path: &Path, now: Instant) -> Result<Self> {
        let device = backend
            .default_output_device()
            .ok_or_else(|| anyhow!("No audio output device available"))?;
        let device_id = backend.device_id(&device);
        let health = Arc::new(StreamHealth::new());
        let stream = backend
            .open_device(&device, Arc::clone(&health))
            .context("Failed to open audio output device")?;
        let speed = 1.0;
        let (sink, stretch) = build_stretched_sink(&stream, path, Duration::ZERO, speed, false)?;
        Ok(Self {
            backend,
            output: ActiveStream {
                stream,
                device: device_id,
                health,
            },
            sink,
            offset: Duration::ZERO,
            speed,
            stretch,
            last_device_check: now,
            failed_switch_target: None,
            recovery: None,
        })
    }

    fn load(&mut self, path: &Path, start: Duration, play: bool) -> Result<()> {
        let (sink, stretch) =
            build_stretched_sink(&self.output.stream, path, start, self.speed, play)?;
        self.sink = sink;
        self.offset = start;
        self.stretch = stretch;
        Ok(())
    }

    fn reopen_default_and_load(
        &mut self,
        path: &Path,
        start: Duration,
        play: bool,
        now: Instant,
    ) -> Result<()> {
        let device = self
            .backend
            .default_output_device()
            .ok_or_else(|| anyhow!("No audio output device available"))?;
        let device_id = self.backend.device_id(&device);
        let health = Arc::new(StreamHealth::new());
        let new_stream = self
            .backend
            .open_device(&device, Arc::clone(&health))
            .context("Failed to open audio output device")?;
        let (new_sink, new_stretch) =
            build_stretched_sink(&new_stream, path, start, self.speed, false)?;
        self.sink.pause();
        if play {
            new_sink.play();
        }
        self.output = ActiveStream {
            stream: new_stream,
            device: device_id,
            health,
        };
        self.sink = new_sink;
        self.offset = start;
        self.stretch = new_stretch;
        self.recovery = None;
        self.failed_switch_target = None;
        self.last_device_check = now;
        Ok(())
    }

    fn needs_reopen_for_play(&self) -> bool {
        if self.stream_failed() {
            return true;
        }
        self.backend
            .default_output_device()
            .is_some_and(|device| self.backend.device_id(&device) != self.output.device)
    }

    fn set_speed(&mut self, speed: f32) {
        self.speed = clamp_speed(speed);
        self.stretch.set_speed(self.speed);
    }

    fn seek_and_play(&mut self, path: &Path, start: Duration) -> Result<()> {
        let now = Instant::now();
        if self.needs_reopen_for_play() {
            self.reopen_default_and_load(path, start, true, now)
        } else {
            self.last_device_check = now;
            self.failed_switch_target = None;
            self.load(path, start, true)
        }
    }

    fn toggle(&mut self, path: &Path) -> Result<()> {
        if self.playing() {
            self.recovery = None;
            self.sink.pause();
            return Ok(());
        }
        let now = Instant::now();
        let start = if self.sink.empty() {
            Duration::ZERO
        } else {
            self.position()
        };
        if self.needs_reopen_for_play() {
            self.reopen_default_and_load(path, start, true, now)
        } else {
            self.last_device_check = now;
            self.failed_switch_target = None;
            if self.sink.empty() {
                self.load(path, Duration::ZERO, true)?;
            } else {
                self.sink.play();
            }
            Ok(())
        }
    }

    fn pause(&mut self) {
        self.recovery = None;
        self.sink.pause();
    }

    fn position(&self) -> Duration {
        self.offset + self.stretch.position()
    }

    fn playing(&self) -> bool {
        self.recovery.is_some()
            || (!self.stream_failed() && !self.sink.empty() && !self.sink.is_paused())
    }

    fn ended(&self) -> bool {
        self.sink.empty()
    }

    fn stream_failed(&self) -> bool {
        self.output.health.is_failed()
    }

    fn sync_output_at(&mut self, path: &Path, now: Instant) -> OutputSync {
        if self.stream_failed() {
            if self.sink.empty() || (self.sink.is_paused() && self.recovery.is_none()) {
                self.recovery = None;
                return OutputSync::Unchanged;
            }
            if let Some(recovery) = &self.recovery
                && now < recovery.next_retry_at
            {
                return OutputSync::Recovering;
            }
            match self.reopen_default_and_load(path, self.position(), true, now) {
                Ok(()) => OutputSync::Switched {
                    reason: SwitchReason::StreamRecovered,
                },
                Err(error) => {
                    let error = match self.output.health.error_message() {
                        Some(stream_error) => {
                            error.context(format!("Audio output stream failed ({stream_error})"))
                        }
                        None => error,
                    };
                    match &mut self.recovery {
                        None => {
                            self.recovery = Some(RecoveryState {
                                deadline: now + RECOVERY_TIMEOUT,
                                next_retry_at: now + RECOVERY_RETRY_INTERVAL,
                            });
                            OutputSync::Recovering
                        }
                        Some(recovery) if now >= recovery.deadline => {
                            self.recovery = None;
                            OutputSync::Lost(error)
                        }
                        Some(recovery) => {
                            recovery.next_retry_at =
                                (now + RECOVERY_RETRY_INTERVAL).min(recovery.deadline);
                            OutputSync::Recovering
                        }
                    }
                }
            }
        } else {
            self.recovery = None;
            if self.sink.empty()
                || self.sink.is_paused()
                || now.saturating_duration_since(self.last_device_check) < DEVICE_CHECK_INTERVAL
            {
                return OutputSync::Unchanged;
            }
            self.last_device_check = now;
            let Some(current) = self.backend.default_output_device() else {
                return OutputSync::Unchanged;
            };
            let current_id = self.backend.device_id(&current);
            if current_id == self.output.device {
                self.failed_switch_target = None;
                return OutputSync::Unchanged;
            }
            let health = Arc::new(StreamHealth::new());
            let switched = self
                .backend
                .open_device(&current, Arc::clone(&health))
                .context("Failed to open new default audio output device")
                .and_then(|new_stream| {
                    let pos = self.position();
                    let (new_sink, new_stretch) =
                        build_stretched_sink(&new_stream, path, pos, self.speed, false)?;
                    Ok((new_stream, new_sink, new_stretch, pos))
                });
            match switched {
                Ok((new_stream, new_sink, new_stretch, pos)) => {
                    self.sink.pause();
                    new_sink.play();
                    self.output = ActiveStream {
                        stream: new_stream,
                        device: current_id,
                        health,
                    };
                    self.sink = new_sink;
                    self.offset = pos;
                    self.stretch = new_stretch;
                    self.failed_switch_target = None;
                    OutputSync::Switched {
                        reason: SwitchReason::DefaultDeviceChanged,
                    }
                }
                Err(error) => {
                    if self.failed_switch_target.as_ref() != Some(&current_id) {
                        self.failed_switch_target = Some(current_id);
                        OutputSync::SwitchDeferred(error)
                    } else {
                        OutputSync::Unchanged
                    }
                }
            }
        }
    }
}

pub struct Player {
    engine: PlaybackEngine<SystemOutput>,
}

impl Player {
    pub fn new(path: &Path) -> Result<Self> {
        Ok(Self {
            engine: PlaybackEngine::new_at(SystemOutput, path, Instant::now())?,
        })
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.engine.set_speed(speed);
    }

    pub fn seek_and_play(&mut self, path: &Path, start: Duration) -> Result<()> {
        self.engine.seek_and_play(path, start)
    }

    pub fn toggle(&mut self, path: &Path) -> Result<()> {
        self.engine.toggle(path)
    }

    pub fn pause(&mut self) {
        self.engine.pause();
    }

    pub fn position(&self) -> Duration {
        self.engine.position()
    }

    pub fn playing(&self) -> bool {
        self.engine.playing()
    }

    pub fn ended(&self) -> bool {
        self.engine.ended()
    }

    pub fn sync_output(&mut self, path: &Path) -> OutputSync {
        self.engine.sync_output_at(path, Instant::now())
    }

    pub fn stream_failed(&self) -> bool {
        self.engine.stream_failed()
    }
}

fn build_stretched_sink<S: OutputStreamHandle>(
    stream: &S,
    path: &Path,
    start: Duration,
    speed: f32,
    play: bool,
) -> Result<(TrackPlayer, Arc<StretchControl>)> {
    let mut source = open(path)?;
    if !start.is_zero() {
        source
            .try_seek(start)
            .map_err(|error| anyhow!("Failed to seek to target position: {error}"))?;
    }
    let control = Arc::new(StretchControl::new(speed, source.sample_rate()));
    let stretched = TimeStretch::new(source, Arc::clone(&control));
    let sink = TrackPlayer::connect_new(stream.mixer());
    sink.pause();
    sink.append(stretched);
    if play {
        sink.play();
    }
    Ok((sink, control))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::mixer::{MixerSource, mixer};
    use std::{
        collections::{HashMap, HashSet},
        num::NonZero,
        path::PathBuf,
    };

    fn test_mp3_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test.mp3")
    }

    struct MockStreamSlot {
        source: Option<MixerSource>,
        health: Arc<StreamHealth>,
    }

    #[derive(Default)]
    struct MockState {
        default_device: Option<u32>,
        failing_devices: HashSet<u32>,
        streams: HashMap<u32, MockStreamSlot>,
    }

    #[derive(Clone)]
    struct MockBackend {
        state: Arc<Mutex<MockState>>,
    }

    struct MockStream {
        mixer: Mixer,
    }

    impl OutputStreamHandle for MockStream {
        fn mixer(&self) -> &Mixer {
            &self.mixer
        }
    }

    impl MockBackend {
        fn with_default(device: u32) -> Self {
            Self {
                state: Arc::new(Mutex::new(MockState {
                    default_device: Some(device),
                    failing_devices: HashSet::new(),
                    streams: HashMap::new(),
                })),
            }
        }

        fn set_default(&self, device: Option<u32>) {
            self.state.lock().unwrap().default_device = device;
        }

        fn set_device_open_error(&self, device: u32, failing: bool) {
            let mut state = self.state.lock().unwrap();
            if failing {
                state.failing_devices.insert(device);
            } else {
                state.failing_devices.remove(&device);
            }
        }

        fn invalidate_device(&self, device: u32, reason: &str) {
            let mut state = self.state.lock().unwrap();
            if let Some(slot) = state.streams.get_mut(&device) {
                slot.source = None;
                slot.health.mark_failed(reason.to_string());
            }
        }

        fn drain_frames(&self, device: u32, frames: usize) -> Vec<f32> {
            let mut state = self.state.lock().unwrap();
            let Some(slot) = state.streams.get_mut(&device) else {
                return Vec::new();
            };
            let Some(source) = slot.source.as_mut() else {
                return Vec::new();
            };
            source.by_ref().take(frames * 2).collect()
        }
    }

    impl OutputBackend for MockBackend {
        type Device = u32;
        type DeviceId = u32;
        type Stream = MockStream;

        fn default_output_device(&self) -> Option<Self::Device> {
            self.state.lock().unwrap().default_device
        }

        fn device_id(&self, device: &Self::Device) -> Self::DeviceId {
            *device
        }

        fn open_device(
            &self,
            device: &Self::Device,
            health: Arc<StreamHealth>,
        ) -> Result<Self::Stream> {
            let mut state = self.state.lock().unwrap();
            if state.failing_devices.contains(device) {
                return Err(anyhow!("Mock device {device} failed to open"));
            }
            let (mixer_handle, mixer_source) =
                mixer(NonZero::new(2).unwrap(), NonZero::new(44_100).unwrap());
            state.streams.insert(
                *device,
                MockStreamSlot {
                    source: Some(mixer_source),
                    health,
                },
            );
            Ok(MockStream {
                mixer: mixer_handle,
            })
        }
    }

    fn has_audible_signal(samples: &[f32]) -> bool {
        samples.iter().any(|&sample| sample.abs() > 1e-4)
    }

    fn drain_until_audible(backend: &MockBackend, device: u32) -> Vec<f32> {
        let mut collected = Vec::new();
        for _ in 0..40 {
            let chunk = backend.drain_frames(device, 4_410);
            let audible = has_audible_signal(&chunk);
            collected.extend_from_slice(&chunk);
            if audible {
                break;
            }
        }
        collected
    }

    fn assert_device_silent(backend: &MockBackend, device: u32) {
        let _flush_periodic_access_quantum = backend.drain_frames(device, 512);
        let tail = backend.drain_frames(device, 4_410);
        assert!(!has_audible_signal(&tail));
    }

    #[test]
    fn dropping_mixer_source_leaves_sink_non_empty() {
        let path = test_mp3_path();
        let (mixer_handle, mut mixer_source) =
            mixer(NonZero::new(2).unwrap(), NonZero::new(44_100).unwrap());
        let source = open(&path).unwrap();
        let sink = TrackPlayer::connect_new(&mixer_handle);
        sink.append(source);
        sink.play();

        let _pulled: Vec<f32> = mixer_source.by_ref().take(2_048).collect();
        drop(mixer_source);

        assert!(!sink.empty());
        assert!(!sink.is_paused());
    }

    #[test]
    fn system_default_output_device_id_matches_across_queries() {
        let system = SystemOutput;
        if let (Some(first), Some(second)) = (
            system.default_output_device(),
            system.default_output_device(),
        ) {
            assert!(system.device_id(&first) == system.device_id(&second));
        }
    }

    #[test]
    fn switching_default_device_while_playing_moves_audio_at_preserved_position() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let samples_dev1 = drain_until_audible(&backend, 1);
        assert!(has_audible_signal(&samples_dev1));
        let pos_before_switch = engine.position();
        assert!(pos_before_switch > Duration::from_millis(50));

        let t_play = Instant::now();
        backend.set_default(Some(2));
        assert!(matches!(
            engine.sync_output_at(&path, t_play + Duration::from_millis(100)),
            OutputSync::Unchanged
        ));

        let synced = engine.sync_output_at(&path, t_play + DEVICE_CHECK_INTERVAL);
        assert!(matches!(
            synced,
            OutputSync::Switched {
                reason: SwitchReason::DefaultDeviceChanged
            }
        ));
        assert_eq!(engine.position(), pos_before_switch);
        assert!(engine.playing());

        assert_device_silent(&backend, 1);

        let new_samples = drain_until_audible(&backend, 2);
        assert!(has_audible_signal(&new_samples));
        assert!(engine.position() > pos_before_switch);
    }

    #[test]
    fn switching_default_device_while_paused_plays_on_new_device_on_toggle_and_seek() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let _ = drain_until_audible(&backend, 1);
        let paused_pos = engine.position();
        assert!(paused_pos > Duration::from_millis(50));

        engine.toggle(&path).unwrap();
        assert!(!engine.playing());

        backend.set_default(Some(2));
        assert!(matches!(
            engine.sync_output_at(&path, t0 + DEVICE_CHECK_INTERVAL),
            OutputSync::Unchanged
        ));

        engine.toggle(&path).unwrap();
        assert!(engine.playing());
        assert_eq!(engine.position(), paused_pos);
        assert_device_silent(&backend, 1);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
        assert!(engine.position() > paused_pos);

        engine.toggle(&path).unwrap();
        assert!(!engine.playing());

        backend.set_default(Some(3));
        let seek_target = Duration::from_secs(2);
        engine.seek_and_play(&path, seek_target).unwrap();
        assert!(engine.playing());
        assert_device_silent(&backend, 2);
        assert!(has_audible_signal(&drain_until_audible(&backend, 3)));
        assert!(engine.position() > seek_target);
    }

    #[test]
    fn invalidating_active_stream_while_playing_recovers_immediately_onto_new_default() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let _ = drain_until_audible(&backend, 1);
        let pos_before_unplug = engine.position();
        assert!(pos_before_unplug > Duration::from_millis(50));

        backend.set_default(Some(2));
        backend.invalidate_device(1, "AUDCLNT_E_DEVICE_INVALIDATED");
        assert!(engine.stream_failed());
        assert!(!engine.ended());

        let synced = engine.sync_output_at(&path, t0 + Duration::from_millis(10));
        assert!(matches!(
            synced,
            OutputSync::Switched {
                reason: SwitchReason::StreamRecovered
            }
        ));
        assert!(!engine.stream_failed());
        assert!(engine.playing());
        assert_eq!(engine.position(), pos_before_unplug);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
        assert!(engine.position() > pos_before_unplug);
    }

    #[test]
    fn invalidating_active_stream_with_temporary_outage_recovers_before_timeout() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let _ = drain_until_audible(&backend, 1);
        let pos_before_unplug = engine.position();

        backend.set_default(None);
        backend.invalidate_device(1, "device removed");

        assert!(matches!(
            engine.sync_output_at(&path, t0),
            OutputSync::Recovering
        ));
        assert!(engine.playing());

        assert!(matches!(
            engine.sync_output_at(&path, t0 + Duration::from_millis(50)),
            OutputSync::Recovering
        ));
        assert!(matches!(
            engine.sync_output_at(&path, t0 + RECOVERY_RETRY_INTERVAL),
            OutputSync::Recovering
        ));
        assert!(engine.playing());

        backend.set_default(Some(2));
        let recovered = engine.sync_output_at(&path, t0 + RECOVERY_RETRY_INTERVAL * 2);
        assert!(matches!(
            recovered,
            OutputSync::Switched {
                reason: SwitchReason::StreamRecovered
            }
        ));
        assert!(!engine.stream_failed());
        assert!(engine.playing());
        assert_eq!(engine.position(), pos_before_unplug);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
    }

    #[test]
    fn invalidating_active_stream_with_no_replacement_expires_after_timeout() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let _ = drain_until_audible(&backend, 1);
        let pos_before_unplug = engine.position();

        backend.set_default(None);
        backend.invalidate_device(1, "endpoint unplugged");

        assert!(matches!(
            engine.sync_output_at(&path, t0),
            OutputSync::Recovering
        ));
        assert!(engine.playing());

        for step in 1..6 {
            let now = t0 + RECOVERY_RETRY_INTERVAL * step;
            assert!(matches!(
                engine.sync_output_at(&path, now),
                OutputSync::Recovering
            ));
            assert!(engine.playing());
        }

        let outcome = engine.sync_output_at(&path, t0 + RECOVERY_TIMEOUT);
        match outcome {
            OutputSync::Lost(error) => {
                assert!(format!("{error:#}").contains("endpoint unplugged"));
            }
            other => panic!("expected OutputSync::Lost, got {other:?}"),
        }
        assert!(engine.stream_failed());
        assert!(!engine.playing());
        assert_eq!(engine.position(), pos_before_unplug);
    }

    #[test]
    fn invalidating_active_stream_while_paused_recovers_on_next_toggle() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        let _ = drain_until_audible(&backend, 1);
        let paused_pos = engine.position();
        engine.toggle(&path).unwrap();
        assert!(!engine.playing());

        backend.set_default(Some(2));
        backend.invalidate_device(1, "headphones unplugged while paused");
        assert!(engine.stream_failed());
        assert!(!engine.playing());

        assert!(matches!(
            engine.sync_output_at(&path, t0 + DEVICE_CHECK_INTERVAL),
            OutputSync::Unchanged
        ));
        assert!(!engine.playing());

        engine.toggle(&path).unwrap();
        assert!(!engine.stream_failed());
        assert!(engine.playing());
        assert_eq!(engine.position(), paused_pos);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
        assert!(engine.position() > paused_pos);
    }

    #[test]
    fn invalidating_active_stream_after_eof_restarts_from_zero_on_toggle() {
        let path = test_mp3_path();
        let total = super::super::duration(&path)
            .unwrap()
            .expect("test.mp3 should have a known duration");
        let near_end = total.saturating_sub(Duration::from_millis(200));

        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.seek_and_play(&path, near_end).unwrap();
        for _ in 0..40 {
            let _ = backend.drain_frames(1, 4_410);
            if engine.ended() {
                break;
            }
        }
        assert!(engine.ended());

        backend.set_default(Some(2));
        backend.invalidate_device(1, "unplugged after eof");
        assert!(engine.stream_failed());
        assert!(matches!(
            engine.sync_output_at(&path, t0 + DEVICE_CHECK_INTERVAL),
            OutputSync::Unchanged
        ));

        engine.toggle(&path).unwrap();
        assert!(!engine.stream_failed());
        assert!(engine.playing());
        assert_eq!(engine.position(), Duration::ZERO);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
        assert!(engine.position() < near_end);
    }

    #[test]
    fn unopenable_new_default_defers_switch_once_and_switches_when_available() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        assert!(has_audible_signal(&drain_until_audible(&backend, 1)));

        let t_play = Instant::now();
        backend.set_device_open_error(2, true);
        backend.set_default(Some(2));

        let first = engine.sync_output_at(&path, t_play + DEVICE_CHECK_INTERVAL);
        assert!(matches!(first, OutputSync::SwitchDeferred(_)));
        assert!(engine.playing());
        assert!(!engine.stream_failed());
        assert!(has_audible_signal(&drain_until_audible(&backend, 1)));

        let second = engine.sync_output_at(&path, t_play + DEVICE_CHECK_INTERVAL * 2);
        assert!(matches!(second, OutputSync::Unchanged));
        assert!(has_audible_signal(&drain_until_audible(&backend, 1)));

        backend.set_device_open_error(2, false);
        let third = engine.sync_output_at(&path, t_play + DEVICE_CHECK_INTERVAL * 3);
        assert!(matches!(
            third,
            OutputSync::Switched {
                reason: SwitchReason::DefaultDeviceChanged
            }
        ));
        assert_device_silent(&backend, 1);
        assert!(has_audible_signal(&drain_until_audible(&backend, 2)));
    }

    #[test]
    fn pause_clears_pending_recovery_so_sync_does_not_auto_resume() {
        let path = test_mp3_path();
        let backend = MockBackend::with_default(1);
        let t0 = Instant::now();
        let mut engine = PlaybackEngine::new_at(backend.clone(), &path, t0).unwrap();

        engine.toggle(&path).unwrap();
        assert!(engine.playing());

        backend.set_default(None);
        backend.invalidate_device(1, "unplugged");
        assert!(matches!(
            engine.sync_output_at(&path, t0 + DEVICE_CHECK_INTERVAL),
            OutputSync::Recovering
        ));
        assert!(engine.playing());

        engine.pause();
        assert!(!engine.playing());

        backend.set_default(Some(2));
        assert!(matches!(
            engine.sync_output_at(&path, t0 + DEVICE_CHECK_INTERVAL + RECOVERY_RETRY_INTERVAL),
            OutputSync::Unchanged
        ));
        assert!(!engine.playing());
    }
}
