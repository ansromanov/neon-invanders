//! Real-time synthesizer: adaptive music and sound effects, no audio files.
//! `Synth` renders samples and knows nothing about devices; `Audio` runs it on one.

use crate::game::Rng;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sound {
    PlayerShot,
    EnemyShot,
    EnemyHit,
    Explosion,
    BossExplosion,
    PlayerHit,
    ShieldHit,
    Bonus,
    WaveClear,
    GameOver,
    Menu,
}

/// What the music should do right now. Sent every frame, applied smoothly.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mix {
    pub theme: usize,
    /// 0.0 to 1.0: brings in hats, the arpeggio and the lead.
    pub intensity: f32,
    pub drums: bool,
    /// Pause and menus: the music sounds as if from behind a wall.
    pub muffled: bool,
    pub sound_volume: f32,
    pub music_volume: f32,
}

enum Command {
    /// Sound and its stereo position, -1.0 to 1.0.
    Play(Sound, f32),
    Mix(Mix),
}

struct Theme {
    bpm: f32,
    /// One chord per bar, MIDI notes; the bass plays the first one two octaves down.
    chords: [[u8; 3]; 4],
    /// Bass notes in 16ths: 0 is a rest, 1 the root, 2 the root an octave up, 3 the fifth.
    bass: [u8; 16],
    /// Melody for one bar: MIDI note and length in 16ths. The three phrases come from the
    /// original game.
    lead: [(u8, usize); 7],
}

const THEMES: [Theme; 3] = [
    // Synthwave, A minor.
    Theme {
        bpm: 120.0,
        chords: [[57, 60, 64], [53, 57, 60], [60, 64, 67], [55, 59, 62]],
        bass: [1, 0, 1, 1, 0, 1, 2, 0, 1, 0, 1, 1, 0, 3, 2, 0],
        lead: [(69, 3), (72, 1), (76, 2), (72, 2), (69, 4), (67, 2), (65, 2)],
    },
    // Dark techno, E phrygian.
    Theme {
        bpm: 140.0,
        chords: [[52, 55, 59], [53, 57, 60], [52, 55, 59], [50, 53, 57]],
        bass: [1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 2, 0, 1, 3],
        lead: [(64, 2), (65, 2), (64, 2), (62, 2), (60, 4), (62, 2), (64, 2)],
    },
    // Boss battle, A minor.
    Theme {
        bpm: 160.0,
        chords: [[57, 60, 64], [53, 57, 60], [55, 59, 62], [52, 56, 59]],
        bass: [1, 1, 2, 1, 1, 2, 1, 1, 1, 1, 2, 1, 3, 1, 2, 3],
        lead: [(72, 2), (74, 2), (76, 2), (77, 2), (79, 4), (77, 2), (76, 2)],
    },
];

fn hz(midi: u8) -> f32 {
    440.0 * 2f32.powf((midi as f32 - 69.0) / 12.0)
}

/// One effect voice: a pitch sweep mixed with noise, fading out.
struct Voice {
    delay: f32,
    length: f32,
    from: f32,
    to: f32,
    /// 0.0 is a pure tone, 1.0 pure noise.
    noise: f32,
    gain: f32,
    pan: f32,
    age: f32,
    phase: f32,
    low: f32,
}

#[derive(Default, Clone, Copy)]
struct Osc(f32);

impl Osc {
    fn next(&mut self, hz: f32, dt: f32) -> f32 {
        self.0 = (self.0 + hz * dt).fract();
        self.0
    }
    /// Sawtooth with its step smoothed (PolyBLEP), so high notes do not alias.
    fn saw(&mut self, hz: f32, dt: f32) -> f32 {
        let (p, w) = (self.next(hz, dt), hz * dt);
        2.0 * p - 1.0 - blep(p, w)
    }
    fn square(&mut self, hz: f32, width: f32, dt: f32) -> f32 {
        let (p, w) = (self.next(hz, dt), hz * dt);
        let sign = if p < width { 1.0 } else { -1.0 };
        sign + blep(p, w) - blep((p - width).rem_euclid(1.0), w)
    }
}

fn blep(p: f32, w: f32) -> f32 {
    if p < w {
        let t = p / w;
        2.0 * t - t * t - 1.0
    } else if p > 1.0 - w {
        let t = (p - 1.0) / w;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

/// Two-pole resonant low-pass (Chamberlin state variable filter).
#[derive(Default)]
struct Filter {
    low: f32,
    band: f32,
}

impl Filter {
    fn next(&mut self, x: f32, cutoff: f32, damping: f32, dt: f32) -> f32 {
        // Above about a sixth of the sample rate this filter is unstable.
        let f = 2.0 * (std::f32::consts::PI * (cutoff * dt).min(0.16)).sin();
        self.low += f * self.band;
        self.band += f * (x - self.low - damping * self.band);
        self.low
    }
}

pub struct Synth {
    dt: f32,
    commands: Receiver<Command>,
    beat: Arc<AtomicU32>,
    rng: Rng,
    /// False until the first buffer: sounds queued while the device was opening are stale.
    started: bool,
    mix: Mix,
    voices: Vec<Voice>,
    playing: usize,
    step: usize,
    step_age: f32,
    intensity: f32,
    muffle: f32,
    volume: (f32, f32),
    kick_age: f32,
    kick: Osc,
    bass: [Osc; 2],
    bass_hz: f32,
    bass_filter: Filter,
    arp: Osc,
    pad: [Osc; 6],
    pad_filter: Filter,
    lead: [Osc; 2],
    lead_hz: f32,
    lead_age: f32,
    hat_low: f32,
    delay: VecDeque<(f32, f32)>,
    wall: [Filter; 2],
}

impl Synth {
    fn new(sample_rate: f32, commands: Receiver<Command>, beat: Arc<AtomicU32>) -> Self {
        // Pads start out of phase, otherwise every chord begins with a click.
        let pad = std::array::from_fn(|i| Osc(i as f32 * 0.17));
        Self {
            dt: 1.0 / sample_rate,
            commands,
            beat,
            rng: Rng::new(99),
            started: false,
            mix: Mix {
                theme: 0,
                intensity: 0.0,
                drums: false,
                muffled: true,
                sound_volume: 0.0,
                music_volume: 0.0,
            },
            voices: Vec::with_capacity(64),
            playing: 0,
            step: 0,
            step_age: 0.0,
            intensity: 0.0,
            muffle: 1.0,
            volume: (0.0, 0.0),
            kick_age: 9.0,
            kick: Osc::default(),
            bass: Default::default(),
            bass_hz: 0.0,
            bass_filter: Filter::default(),
            arp: Osc::default(),
            pad,
            pad_filter: Filter::default(),
            lead: Default::default(),
            lead_hz: 0.0,
            lead_age: 9.0,
            hat_low: 0.0,
            delay: vec![(0.0, 0.0); (sample_rate * 0.36) as usize].into(),
            wall: Default::default(),
        }
    }

    /// Fills interleaved frames. Extra channels stay silent, mono gets the average.
    fn render<T: cpal::SizedSample + cpal::FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
    ) {
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Play(sound, pan) if self.started => self.play(sound, pan),
                Command::Play(..) => {}
                Command::Mix(mix) => self.mix = mix,
            }
        }
        self.started = true;
        for frame in out.chunks_mut(channels) {
            let (l, r) = self.next();
            for (i, sample) in frame.iter_mut().enumerate() {
                *sample = T::from_sample(match i {
                    _ if channels == 1 => (l + r) * 0.5,
                    0 => l,
                    1 => r,
                    _ => 0.0,
                });
            }
        }
        let beat = if self.mix.drums { (-self.kick_age * 7.0).exp() } else { 0.0 };
        self.beat.store((beat * self.volume.1.min(1.0)).to_bits(), Ordering::Relaxed);
    }

    fn play(&mut self, sound: Sound, pan: f32) {
        // delay, length, from Hz, to Hz, noise, gain
        type Note = (f32, f32, f32, f32, f32, f32);
        const fn tune<const N: usize>(notes: [f32; N], gap: f32, length: f32) -> [Note; N] {
            let mut out = [(0.0, 0.0, 0.0, 0.0, 0.0, 0.0); N];
            let mut i = 0;
            while i < N {
                out[i] = (i as f32 * gap, length, notes[i], notes[i], 0.0, 0.22);
                i += 1;
            }
            out
        }
        const BONUS: [Note; 4] = tune([523.25, 659.25, 783.99, 1046.5], 0.06, 0.22);
        const CLEAR: [Note; 6] = tune([440.0, 523.25, 659.25, 880.0, 1046.5, 1318.5], 0.1, 0.5);
        const OVER: [Note; 5] = tune([440.0, 392.0, 349.23, 293.66, 220.0], 0.22, 0.6);
        let notes: &[Note] = match sound {
            Sound::PlayerShot => &[(0.0, 0.13, 1500.0, 220.0, 0.05, 0.16)],
            Sound::EnemyShot => &[(0.0, 0.18, 520.0, 110.0, 0.1, 0.13)],
            Sound::EnemyHit => &[(0.0, 0.06, 900.0, 600.0, 0.4, 0.14)],
            Sound::Explosion => {
                &[(0.0, 0.32, 900.0, 60.0, 0.85, 0.4), (0.0, 0.2, 170.0, 45.0, 0.0, 0.4)]
            }
            Sound::BossExplosion => &[
                (0.0, 1.6, 1200.0, 30.0, 0.9, 0.7),
                (0.0, 1.2, 140.0, 28.0, 0.0, 0.7),
                (0.35, 1.0, 1600.0, 50.0, 0.95, 0.5),
            ],
            Sound::PlayerHit => {
                &[(0.0, 0.8, 1100.0, 40.0, 0.8, 0.6), (0.0, 0.7, 320.0, 35.0, 0.0, 0.5)]
            }
            Sound::ShieldHit => {
                &[(0.0, 0.4, 1800.0, 900.0, 0.0, 0.25), (0.0, 0.3, 1213.0, 640.0, 0.0, 0.2)]
            }
            Sound::Bonus => &BONUS,
            Sound::WaveClear => &CLEAR,
            Sound::GameOver => &OVER,
            Sound::Menu => &[(0.0, 0.07, 660.0, 880.0, 0.0, 0.15)],
        };
        for &(delay, length, from, to, noise, gain) in notes {
            if self.voices.len() == self.voices.capacity() {
                return; // Never allocate on the audio thread.
            }
            let (age, phase, low) = (0.0, 0.0, 0.0);
            self.voices.push(Voice { delay, length, from, to, noise, gain, pan, age, phase, low });
        }
    }

    fn effects(&mut self) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        let dt = self.dt;
        for v in &mut self.voices {
            if v.delay > 0.0 {
                v.delay -= dt;
                continue;
            }
            v.age += dt;
            let t = (v.age / v.length).min(1.0);
            let freq = v.from * (v.to / v.from).powf(t);
            v.phase = (v.phase + freq * dt).fract();
            let tone = (v.phase * TAU + (v.phase * TAU).sin() * 0.6).sin();
            // The sweep of a noisy voice drives its low-pass instead of its pitch.
            let cutoff = (freq * 6.0 * TAU * dt).min(1.0);
            v.low += (self.rng.range(-1.0, 1.0) - v.low) * cutoff;
            let attack = (v.age * 400.0).min(1.0);
            let fade = (1.0 - t) * (1.0 - t);
            let s = (tone * (1.0 - v.noise) + v.low * v.noise * 1.6) * v.gain * attack * fade;
            l += s * (1.0 - v.pan.max(0.0) * 0.7);
            r += s * (1.0 + v.pan.min(0.0) * 0.7);
        }
        self.voices.retain(|v| v.age < v.length);
        (l, r)
    }

    fn next_step(&mut self) {
        self.step = (self.step + 1) % 128;
        let at_bar = self.step.is_multiple_of(16);
        if at_bar && self.playing != self.mix.theme {
            self.playing = self.mix.theme;
            self.step = 0;
        }
        let theme = &THEMES[self.playing];
        let (bar, s) = (self.step / 16, self.step % 16);
        let root = theme.chords[bar % 4][0] - 24;
        if self.mix.drums && s.is_multiple_of(4) {
            self.kick_age = 0.0;
            self.kick = Osc::default();
        }
        self.bass_hz = match theme.bass[s] {
            0 => 0.0,
            1 => hz(root),
            2 => hz(root + 12),
            _ => hz(root + 7),
        };
        // The melody sings in the first two bars of every four and rests in the others.
        self.lead_hz = 0.0;
        if bar % 4 < 2 {
            let mut at = 0;
            for (note, length) in theme.lead {
                if (at..at + length).contains(&s) {
                    if at == s {
                        self.lead_age = 0.0;
                    }
                    self.lead_hz = hz(note);
                }
                at += length;
            }
        }
    }

    fn music(&mut self) -> (f32, f32) {
        let dt = self.dt;
        let theme = &THEMES[self.playing];
        let step_length = 60.0 / theme.bpm / 4.0;
        self.step_age += dt;
        if self.step_age >= step_length {
            self.step_age -= step_length;
            self.next_step();
        }
        let theme = &THEMES[self.playing];
        let (bar, s) = (self.step / 16, self.step % 16);
        let chord = theme.chords[bar % 4];
        let age = self.step_age;
        // Short fades at both ends of a step keep every note free of clicks.
        let gate = (age * 300.0).min(1.0) * ((step_length - age) * 300.0).clamp(0.0, 1.0);
        let level = self.intensity;
        let layer = |from: f32| ((level - from) * 4.0).clamp(0.0, 1.0);

        self.kick_age += dt;
        self.lead_age += dt;
        let duck = 1.0 - 0.7 * (-self.kick_age * 9.0).exp();

        let kick_hz = 45.0 + 170.0 * (-self.kick_age * 32.0).exp();
        let kick = (self.kick.next(kick_hz, dt) * TAU).sin() * (-self.kick_age * 7.5).exp();

        let white = self.rng.range(-1.0, 1.0);
        self.hat_low += (white - self.hat_low) * 0.6;
        let drums = if self.mix.drums { 1.0 } else { 0.0 };
        let hat_gain = match s % 4 {
            2 => 0.12,
            _ => 0.06 * layer(0.35),
        };
        let hat = (white - self.hat_low) * (-age * 55.0).exp() * hat_gain * drums;
        let snare_age = (s % 8) as f32 * step_length + age - 4.0 * step_length;
        let snare = if snare_age >= 0.0 { white * (-snare_age * 16.0).exp() * 0.2 } else { 0.0 };
        let snare = snare * drums * layer(0.05);

        let mut bass = 0.0;
        if self.bass_hz > 0.0 {
            let saws =
                self.bass[0].saw(self.bass_hz, dt) + self.bass[1].saw(self.bass_hz * 1.006, dt);
            bass = saws * 0.5 * gate;
        }
        let bass_cutoff = 180.0 + (500.0 + 1400.0 * level) * (-age * 14.0).exp();
        let bass = self.bass_filter.next(bass, bass_cutoff, 0.6, dt) * 0.42 * duck * drums;

        let mut pad = 0.0;
        for (i, osc) in self.pad.iter_mut().enumerate() {
            let detune = if i < 3 { 0.996 } else { 1.004 };
            pad += osc.saw(hz(chord[i % 3]) * detune, dt);
        }
        let pad = self.pad_filter.next(pad, 500.0 + 700.0 * level, 1.2, dt) * 0.035 * duck;

        // The arpeggio climbs the chord and its octave, then starts over.
        let note = chord[s % 3] + 12 * ((s / 3) % 2) as u8;
        let width = 0.3 + 0.15 * (self.step as f32 * 0.2).sin();
        let arp_gain = if self.mix.drums { layer(0.15) } else { 0.7 };
        let arp =
            self.arp.square(hz(note), width, dt) * gate * (-age * 14.0).exp() * 0.07 * arp_gain;

        let mut lead = 0.0;
        if self.lead_hz > 0.0 {
            let vibrato =
                1.0 + 0.006 * (self.lead_age * 5.5 * TAU).sin() * (self.lead_age * 3.0).min(1.0);
            let f = self.lead_hz * vibrato;
            lead = (self.lead[0].saw(f, dt) + self.lead[1].saw(f * 1.008, dt)) * 0.055;
            lead *= (self.lead_age * 60.0).min(1.0) * (0.55 + 0.45 * (-self.lead_age * 5.0).exp());
            lead *= layer(0.4) * drums;
        }

        // Ping-pong echo for the high voices.
        let (dl, dr) = self.delay.pop_front().unwrap_or_default();
        self.delay.push_back((arp + lead * 0.8 + dr * 0.45, dl * 0.45));

        let middle = kick * 0.6 * drums + snare + bass + pad;
        let l = middle + hat * 0.8 + arp * 0.5 + lead * 1.1 + dl * 0.5;
        let r = middle + hat * 1.1 + arp * 1.0 + lead * 0.8 + dr * 0.5;
        (l, r)
    }

    fn next(&mut self) -> (f32, f32) {
        // Every control glides, so no change is audible as a click.
        let glide = |value: &mut f32, target: f32, rate: f32| *value += (target - *value) * rate;
        let slow = self.dt * 5.0;
        glide(&mut self.intensity, self.mix.intensity, slow * 0.3);
        glide(&mut self.muffle, if self.mix.muffled { 1.0 } else { 0.0 }, slow);
        glide(&mut self.volume.0, self.mix.sound_volume, slow * 4.0);
        glide(&mut self.volume.1, self.mix.music_volume, slow);

        let (mut l, mut r) = self.music();
        let cutoff = 400.0 * (18.0 * (1.0 - self.muffle)).max(1.0);
        l += (self.wall[0].next(l, cutoff, 1.2, self.dt) - l) * self.muffle;
        r += (self.wall[1].next(r, cutoff, 1.2, self.dt) - r) * self.muffle;
        let (el, er) = self.effects();
        (
            (l * self.volume.1 + el * self.volume.0).tanh(),
            (r * self.volume.1 + er * self.volume.0).tanh(),
        )
    }
}

/// Handle to the running audio stream. A machine without sound just plays silently.
pub struct Audio {
    commands: Sender<Command>,
    beat: Arc<AtomicU32>,
    #[cfg(target_arch = "wasm32")]
    _stream: Option<cpal::Stream>,
}

impl Audio {
    /// In a browser, call it from a key press or a click: sound is blocked before that.
    pub fn start() -> Self {
        let (commands, receiver) = channel();
        let beat = Arc::new(AtomicU32::new(0));
        let shared = beat.clone();
        let open =
            move || open_stream(receiver, shared).inspect_err(|e| log::warn!("no sound: {e}")).ok();
        #[cfg(target_arch = "wasm32")]
        return Self { commands, beat, _stream: open() };
        // Some audio drivers take seconds to open, and the game must not wait for them.
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::thread::spawn(move || {
                let _stream = open();
                loop {
                    std::thread::park();
                }
            });
            Self { commands, beat }
        }
    }

    // Sending fails only when there is no stream, and then nobody has to hear it.
    pub fn play(&self, sound: Sound, pan: f32) {
        let _ = self.commands.send(Command::Play(sound, pan));
    }

    pub fn mix(&self, mix: Mix) {
        let _ = self.commands.send(Command::Mix(mix));
    }

    /// 1.0 on every kick drum, fading to 0.0 before the next one.
    pub fn beat(&self) -> f32 {
        f32::from_bits(self.beat.load(Ordering::Relaxed))
    }
}

fn open_stream(
    commands: Receiver<Command>,
    beat: Arc<AtomicU32>,
) -> Result<cpal::Stream, Box<dyn std::error::Error>> {
    let device = cpal::default_host().default_output_device().ok_or("no output device")?;
    let config = device.default_output_config()?;
    let synth = Synth::new(config.sample_rate() as f32, commands, beat);
    fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        mut synth: Synth,
    ) -> Result<cpal::Stream, cpal::Error> {
        static REPORTED: OnceLock<()> = OnceLock::new();
        let channels = config.channels as usize;
        device.build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| synth.render(out, channels),
            |e| {
                // One line is enough: a lost device repeats its error for every buffer.
                REPORTED.get_or_init(|| log::warn!("audio stream: {e}"));
            },
            None,
        )
    }
    let format = config.sample_format();
    let config = config.into();
    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, config, synth)?,
        cpal::SampleFormat::I16 => build::<i16>(&device, config, synth)?,
        cpal::SampleFormat::I32 => build::<i32>(&device, config, synth)?,
        other => return Err(format!("unsupported sample format {other}").into()),
    };
    stream.play()?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synth_output_is_clean() {
        for rate in [44_100, 48_000, 96_000] {
            for theme in 0..THEMES.len() {
                let (tx, rx) = channel();
                let mut synth = Synth::new(rate as f32, rx, Arc::default());
                synth.render::<f32>(&mut [], 2);
                tx.send(Command::Mix(Mix {
                    theme,
                    intensity: 1.0,
                    drums: true,
                    muffled: false,
                    sound_volume: 1.0,
                    music_volume: 1.0,
                }))
                .unwrap();
                for sound in [Sound::PlayerShot, Sound::BossExplosion, Sound::WaveClear] {
                    tx.send(Command::Play(sound, 0.5)).unwrap();
                }
                let mut out = vec![0f32; rate * 2 * 10];
                synth.render(&mut out, 2);
                assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
                let tail = &out[out.len() / 2..];
                let rms = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
                assert!((0.03..0.5).contains(&rms), "theme {theme} at {rate} Hz: rms {rms}");
                assert_eq!(synth.playing, theme);
                assert!(synth.voices.is_empty());
            }
        }
    }

    #[test]
    fn volume_zero_is_silence() {
        let (tx, rx) = channel();
        let mut synth = Synth::new(48_000.0, rx, Arc::default());
        synth.render::<f32>(&mut [], 2);
        tx.send(Command::Play(Sound::Explosion, 0.0)).unwrap();
        let mut out = vec![1f32; 48_000];
        synth.render(&mut out, 2);
        assert!(out.iter().all(|s| s.abs() < 1e-6));
    }
}
