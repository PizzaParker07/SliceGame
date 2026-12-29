//! Kısa arayüz sesleri. Ses kartı yoksa ya da açılamazsa sessizce geçilir.

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use gpui::{InteractiveElement, MouseButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Tap,
    Tick,
    On,
    Off,
    Open,
    Ready,
    Knock,
    Fail,
}

impl Sound {
    const ALL: [Self; 8] = [
        Self::Tap,
        Self::Tick,
        Self::On,
        Self::Off,
        Self::Open,
        Self::Ready,
        Self::Knock,
        Self::Fail,
    ];

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Tap => include_bytes!("../assets/sounds/tap.wav"),
            Self::Tick => include_bytes!("../assets/sounds/tick.wav"),
            Self::On => include_bytes!("../assets/sounds/on.wav"),
            Self::Off => include_bytes!("../assets/sounds/off.wav"),
            Self::Open => include_bytes!("../assets/sounds/open.wav"),
            Self::Ready => include_bytes!("../assets/sounds/ready.wav"),
            Self::Knock => include_bytes!("../assets/sounds/knock.wav"),
            Self::Fail => include_bytes!("../assets/sounds/fail.wav"),
        }
    }
}

/// Aynı ses bundan sık çalmaz; sürgüde takırtı değil tıkırtı olsun.
const APART: Duration = Duration::from_millis(38);

static QUIET: AtomicBool = AtomicBool::new(false);
static PLAYER: OnceLock<Sender<(Sound, f32)>> = OnceLock::new();

pub fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

pub fn set_quiet(quiet: bool) {
    QUIET.store(quiet, Ordering::Relaxed);
}

pub fn play(sound: Sound) {
    play_at(sound, 1.0);
}

/// `speed` sesi inceltir ya da kalınlaştırır.
pub fn play_at(sound: Sound, speed: f32) {
    if quiet() || cfg!(test) {
        return;
    }
    let _ = PLAYER.get_or_init(start).send((sound, speed));
}

/// Kendi hazırladığımız dosyalar: 44 baytlık başlık, tek kanal, 16 bit, 44100 Hz.
fn samples(sound: Sound) -> Vec<f32> {
    let (pairs, _) = sound.bytes()[44..].as_chunks::<2>();
    let one = |pair: &[u8; 2]| f32::from(i16::from_le_bytes(*pair)) / 32768.0;
    pairs.iter().map(one).collect()
}

fn start() -> Sender<(Sound, f32)> {
    let (tell, asked) = channel::<(Sound, f32)>();
    thread::spawn(move || {
        // Ses aygıtı bu iş parçacığında yaşar; açılamazsa kuyruk boşa akar.
        let Some(output) = Output::open() else { return };
        let sounds = Sound::ALL.map(samples);
        let mut last = [None::<Instant>; Sound::ALL.len()];
        while let Ok((sound, speed)) = asked.recv() {
            let last = &mut last[sound as usize];
            if last.is_none_or(|at| at.elapsed() >= APART) {
                *last = Some(Instant::now());
                output.play(sounds[sound as usize].clone(), speed);
            }
        }
    });
    tell
}

#[cfg(not(target_os = "linux"))]
struct Output(rodio::MixerDeviceSink);
#[cfg(not(target_os = "linux"))]
impl Output {
    fn open() -> Option<Self> {
        let mut sink = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
        sink.log_on_drop(false);
        Some(Self(sink))
    }

    fn play(&self, samples: Vec<f32>, speed: f32) {
        // Hız, örnekleme hızını kaydırarak verilir: ses incelir ya da kalınlaşır.
        let rate = std::num::NonZero::new((44_100.0 * speed.clamp(0.5, 2.0)) as u32);
        let one = std::num::NonZero::new(1);
        if let (Some(rate), Some(one)) = (rate, one) {
            let buffer = rodio::buffer::SamplesBuffer::new(one, rate, samples);
            self.0.mixer().add(buffer);
        }
    }
}

#[cfg(target_os = "linux")]
struct Output;
#[cfg(target_os = "linux")]
impl Output {
    fn open() -> Option<Self> {
        None
    }

    fn play(&self, _: Vec<f32>, _: f32) {}
}

/// Basılınca tıklayan her şey.
pub trait Taps: InteractiveElement {
    fn taps(self) -> Self {
        self.on_mouse_down(MouseButton::Left, |_, _, _| play(Sound::Tap))
    }
}
impl<T: InteractiveElement> Taps for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_short_and_readable() {
        for (i, sound) in Sound::ALL.into_iter().enumerate() {
            assert_eq!(sound as usize, i);
            let bytes = sound.bytes();
            assert_eq!((&bytes[..4], &bytes[36..40]), (&b"RIFF"[..], &b"data"[..]));
            let samples = samples(sound);
            assert!((800..70_000).contains(&samples.len()), "{sound:?}");
            let peak = samples.iter().fold(0f32, |a, s| a.max(s.abs()));
            assert!((0.05..0.6).contains(&peak), "{sound:?} {peak}");
        }
    }
}
