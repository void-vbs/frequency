//! Voice changer. Off, the sound does not even pass through here.
//!
//! Everything is allocated when it is created. Changing voice runs the old and
//! the new one together for a moment and fades between them.

pub(crate) mod effects;
mod neural;
mod shift;

use serde::{Deserialize, Serialize};

use effects::{Biquad, Envelope, Loop, Noise, Oscillator, Room, ease, saturate};
pub use neural::{ModelError, Neural, supported as neural_supported};
use shift::{Shift, Shifter};

/// Samples the fade between two voices takes, 20 ms.
const FADE: f32 = 960.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// Off.
    #[default]
    Natural,
    Deep,
    High,
    Feminine,
    Anime,
    Squirrel,
    Giant,
    Monster,
    Robot,
    Alien,
    Radio,
    Telephone,
    Cave,
    /// These need [`Neural`]. Without it they sound like the natural voice.
    #[serde(rename = "ai_girl")]
    AiGirl,
    #[serde(rename = "ai_anime")]
    AiAnime,
    #[serde(rename = "ai_boy")]
    AiBoy,
    #[serde(rename = "ai_narrator")]
    AiNarrator,
}

impl Preset {
    pub fn is_neural(self) -> bool {
        Self::AI.contains(&self)
    }

    pub const AI: [Self; 4] = [Self::AiGirl, Self::AiAnime, Self::AiBoy, Self::AiNarrator];
    /// Those that need nothing else.
    pub const ALL: [Self; 13] = [
        Self::Natural,
        Self::Deep,
        Self::High,
        Self::Feminine,
        Self::Anime,
        Self::Squirrel,
        Self::Giant,
        Self::Monster,
        Self::Robot,
        Self::Alien,
        Self::Radio,
        Self::Telephone,
        Self::Cave,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSettings {
    pub preset: Preset,
    /// Semitones added to the voice's own pitch, -12 to 12.
    pub pitch: f32,
    /// Semitones the formants move besides, -6 to 6.
    pub formant: f32,
    /// How much of the effect, 0 to 1.
    pub intensity: f32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self { preset: Preset::Natural, pitch: 0.0, formant: 0.0, intensity: 1.0 }
    }
}

/// Recipe of a voice. Zero means that a part is not used.
#[derive(Clone, Copy)]
struct Design {
    /// Semitones.
    pitch: f32,
    formant: f32,
    /// Brings any speaker to this usual pitch, in hertz.
    target: f32,
    /// Melody of the speech; 1 leaves it alone.
    melody: f32,
    /// Speaks on a single note of these hertz.
    note: f32,
    /// Hertz and semitones.
    vibrato: (f32, f32),
    growl: f32,
    /// Milliseconds and feedback of a metal tube.
    tube: (f32, f32),
    /// Hertz and depth.
    ring: (f32, f32),
    /// Keeps only what is between these hertz.
    band: (f32, f32),
    drive: f32,
    hiss: f32,
    bass_db: f32,
    treble_db: f32,
    gain_db: f32,
    /// Milliseconds, feedback and level.
    echo: (f32, f32, f32),
    /// Size and level.
    room: (f32, f32),
}

const PLAIN: Design = Design {
    pitch: 0.0,
    formant: 0.0,
    target: 0.0,
    melody: 1.0,
    note: 0.0,
    vibrato: (0.0, 0.0),
    growl: 0.0,
    tube: (0.0, 0.0),
    ring: (0.0, 0.0),
    band: (0.0, 0.0),
    drive: 0.0,
    hiss: 0.0,
    bass_db: 0.0,
    treble_db: 0.0,
    gain_db: 0.0,
    echo: (0.0, 0.0, 0.0),
    room: (0.0, 0.0),
};

impl Design {
    fn of(preset: Preset) -> Self {
        match preset {
            Preset::Natural | Preset::AiGirl | Preset::AiAnime | Preset::AiBoy | Preset::AiNarrator => PLAIN,
            Preset::Deep => Self { pitch: -4.0, formant: -2.0, bass_db: 3.0, ..PLAIN },
            Preset::High => Self { pitch: 4.0, formant: 1.5, ..PLAIN },
            Preset::Feminine => Self { target: 205.0, melody: 1.1, bass_db: -3.0, treble_db: 2.0, ..PLAIN },
            Preset::Anime => {
                Self { target: 300.0, melody: 1.25, bass_db: -5.0, treble_db: 4.0, gain_db: 2.0, ..PLAIN }
            }
            Preset::Squirrel => Self { pitch: 11.0, formant: 6.0, ..PLAIN },
            Preset::Giant => Self { pitch: -7.0, formant: -5.0, bass_db: 4.0, room: (0.7, 0.12), ..PLAIN },
            Preset::Monster => {
                Self { pitch: -8.0, formant: -4.0, growl: 0.6, drive: 2.5, bass_db: 4.0, ..PLAIN }
            }
            Preset::Robot => Self { note: 110.0, tube: (2.7, 0.6), gain_db: 2.0, ..PLAIN },
            Preset::Alien => Self {
                pitch: 3.0,
                formant: 3.0,
                vibrato: (6.0, 0.8),
                ring: (70.0, 0.7),
                gain_db: 2.0,
                echo: (90.0, 0.3, 0.25),
                ..PLAIN
            },
            Preset::Radio => Self { band: (450.0, 2800.0), drive: 4.0, hiss: 0.03, gain_db: -2.0, ..PLAIN },
            Preset::Telephone => Self { band: (300.0, 3400.0), drive: 1.2, ..PLAIN },
            Preset::Cave => Self { gain_db: -1.5, echo: (280.0, 0.3, 0.2), room: (0.84, 0.14), ..PLAIN },
        }
    }

    /// The pitch part is what adds delay, so it is left out when it can be.
    fn shifts(&self, settings: &VoiceSettings) -> bool {
        self.pitch != 0.0
            || self.formant != 0.0
            || self.target != 0.0
            || self.note != 0.0
            || settings.pitch != 0.0
            || settings.formant != 0.0
    }
}

/// One complete voice.
struct Engine {
    preset: Preset,
    design: Design,
    shifting: bool,
    settings: VoiceSettings,
    /// Follows `settings.intensity` without steps.
    intensity: f32,
    gain: f32,
    shifter: Shifter,
    vibrato: Oscillator,
    ring: Oscillator,
    tube: Loop,
    band: [Biquad; 4],
    tone: [Biquad; 2],
    envelope: Envelope,
    noise: Noise,
    echo: Loop,
    room: Room,
}

impl Engine {
    fn new() -> Self {
        let filter = Biquad::low_pass(1000.0, 1.0);
        Self {
            preset: Preset::Natural,
            design: PLAIN,
            shifting: false,
            settings: VoiceSettings::default(),
            intensity: 1.0,
            gain: 1.0,
            shifter: Shifter::new(),
            vibrato: Oscillator::default(),
            ring: Oscillator::default(),
            tube: Loop::new(480),
            band: [filter; 4],
            tone: [filter; 2],
            envelope: Envelope::default(),
            noise: Noise::default(),
            echo: Loop::new(24_000),
            room: Room::new(),
        }
    }

    fn start(&mut self, settings: VoiceSettings) {
        let design = Design::of(settings.preset);
        self.preset = settings.preset;
        self.shifting = design.shifts(&settings);
        self.settings = settings;
        self.intensity = settings.intensity;
        self.gain = super::from_db(design.gain_db);
        self.shifter.reset();
        self.vibrato = Oscillator::default();
        self.ring = Oscillator::default();
        self.tube.reset((design.tube.0 * 48.0) as usize);
        let (low, high) = if design.band.1 > 0.0 { design.band } else { (100.0, 10_000.0) };
        // Two in a row with these resonances make a fourth-order Butterworth.
        self.band = [
            Biquad::high_pass(low, 0.541),
            Biquad::high_pass(low, 1.307),
            Biquad::low_pass(high, 0.541),
            Biquad::low_pass(high, 1.307),
        ];
        self.tone = [Biquad::low_shelf(220.0, design.bass_db), Biquad::high_shelf(4000.0, design.treble_db)];
        self.envelope = Envelope::default();
        self.noise = Noise::default();
        self.echo.reset((design.echo.0 * 48.0) as usize);
        self.room.reset();
        self.design = design;
    }

    /// Whether these settings need no more than turning knobs.
    fn fits(&self, settings: &VoiceSettings) -> bool {
        // Once it shifts it keeps doing so, to avoid jumping back and forth in
        // time while somebody moves a control through zero.
        self.preset == settings.preset && (self.shifting || !self.design.shifts(settings))
    }

    fn delay(&self) -> usize {
        if self.shifting { shift::DELAY } else { 0 }
    }

    fn shift(design: &Design, settings: &VoiceSettings, amount: f32, vibrato: f32, voice: &Shifter) -> Shift {
        let mut semitones = design.pitch * amount;
        let mut formant = design.formant * amount;
        let usual = voice.usual_pitch().unwrap_or(150.0);
        let now = voice.pitch().unwrap_or(usual);
        if design.target > 0.0 {
            let distance = (12.0 * (design.target / usual).log2()).clamp(-12.0, 18.0);
            semitones += distance * amount;
            // People with higher voices have shorter throats too.
            formant += (distance * 0.24).clamp(-3.0, 4.0) * amount;
        }
        let melody = 12.0 * (now / usual).log2().clamp(-1.0, 1.0);
        semitones += melody * (design.melody - 1.0) * amount;
        if design.note > 0.0 {
            semitones += 12.0 * (design.note / now).log2() * amount;
        }
        semitones += settings.pitch + design.vibrato.1 * vibrato * amount;
        Shift {
            pitch: (semitones / 12.0).exp2(),
            formant: ((formant + settings.formant) / 12.0).exp2(),
            growl: design.growl * amount,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let design = self.design;
        self.intensity += (self.settings.intensity - self.intensity) * 0.001;
        let amount = self.intensity;
        let mut dry = input;
        if self.shifting {
            let vibrato = if design.vibrato.0 > 0.0 { self.vibrato.next(design.vibrato.0) } else { 0.0 };
            let settings = &self.settings;
            dry = self.shifter.process(input, |voice| Self::shift(&design, settings, amount, vibrato, voice));
        }
        let mut wet = dry;
        if design.tube.1 > 0.0 {
            wet = (wet + self.tube.process(wet, design.tube.1, 0.2)) * (1.0 - design.tube.1 * 0.5);
        }
        if design.ring.1 > 0.0 {
            wet *= 1.0 - design.ring.1 + design.ring.1 * self.ring.next(design.ring.0) * 1.4;
        }
        let banded = design.band.1 > 0.0;
        if banded {
            wet = self.band[..2].iter_mut().fold(wet, |x, f| f.process(x));
        }
        if design.drive > 0.0 {
            let level = self.envelope.process(wet);
            wet = saturate(wet, level, design.drive) + self.noise.next() * level * design.hiss;
        }
        if banded {
            wet = self.band[2..].iter_mut().fold(wet, |x, f| f.process(x));
        }
        if design.bass_db != 0.0 {
            wet = self.tone[0].process(wet);
        }
        if design.treble_db != 0.0 {
            wet = self.tone[1].process(wet);
        }
        let mut out = dry + (wet * self.gain - dry) * amount;
        let direct = out;
        if design.echo.2 > 0.0 {
            out += self.echo.process(direct, design.echo.1, 0.3) * design.echo.2 * amount;
        }
        if design.room.1 > 0.0 {
            out += self.room.process(direct, design.room.0) * design.room.1 * amount;
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Untouched,
    Engine(usize),
    Neural,
}

pub struct Voice {
    wanted: VoiceSettings,
    neural: Option<Box<Neural>>,
    /// It could not keep up, so it stays off until another voice is chosen.
    slow: bool,
    engines: [Engine; 2],
    /// What is heard, and what it is changing to.
    from: Source,
    to: Source,
    /// Samples the new voice still needs before it can be heard.
    warm_up: usize,
    faded: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            wanted: VoiceSettings::default(),
            neural: None,
            slow: false,
            engines: [Engine::new(), Engine::new()],
            from: Source::Untouched,
            to: Source::Untouched,
            warm_up: 0,
            faded: 0.0,
        }
    }
}

impl Voice {
    pub fn set(&mut self, settings: VoiceSettings) {
        if settings.preset != self.wanted.preset {
            self.slow = false;
        }
        let tidy = |v: f32, low: f32, high: f32, or: f32| if v.is_finite() { v.clamp(low, high) } else { or };
        self.wanted = VoiceSettings {
            preset: settings.preset,
            pitch: tidy(settings.pitch, -12.0, 12.0, 0.0),
            formant: tidy(settings.formant, -6.0, 6.0, 0.0),
            intensity: tidy(settings.intensity, 0.0, 1.0, 1.0),
        };
    }

    /// Gives or takes away the voices of the neural network.
    pub fn set_neural(&mut self, neural: Option<Box<Neural>>) {
        for source in [&mut self.from, &mut self.to] {
            if *source == Source::Neural {
                *source = Source::Untouched;
            }
        }
        self.slow = false;
        self.neural = neural;
    }

    /// Whether the chosen voice is off because this PC could not keep up.
    pub fn too_slow(&self) -> bool {
        self.slow
    }

    /// Part of one core that the neural network uses.
    pub fn load(&self) -> f32 {
        if self.to == Source::Neural { self.neural.as_ref().map_or(0.0, |n| n.load()) } else { 0.0 }
    }

    /// Samples of delay that the current voice adds.
    pub fn delay(&self) -> usize {
        match self.to {
            Source::Untouched => 0,
            Source::Engine(i) => self.engines[i].delay(),
            Source::Neural => neural::DELAY,
        }
    }

    fn update(&mut self) {
        if self.to == Source::Neural && self.neural.as_ref().is_some_and(|n| n.too_slow()) {
            self.slow = true;
        }
        let by_network = self.wanted.preset.is_neural();
        let off = self.wanted.preset == Preset::Natural || by_network && (self.slow || self.neural.is_none());
        let fits = match self.to {
            Source::Untouched => off,
            Source::Engine(i) => !off && !by_network && self.engines[i].fits(&self.wanted),
            Source::Neural => !off && by_network,
        };
        if fits {
            match self.to {
                Source::Untouched => {}
                Source::Engine(i) => self.engines[i].settings = self.wanted,
                Source::Neural => {
                    if let Some(neural) = &mut self.neural {
                        neural.set(&self.wanted);
                    }
                }
            }
        } else if self.from == self.to {
            // During a change, the next one waits.
            self.faded = 0.0;
            self.warm_up = 0;
            self.to = if off {
                Source::Untouched
            } else if let Some(neural) = self.neural.as_mut().filter(|_| by_network) {
                neural.reset();
                neural.set(&self.wanted);
                self.warm_up = neural::DELAY + 4800;
                Source::Neural
            } else {
                let free = usize::from(self.from == Source::Engine(0));
                self.engines[free].start(self.wanted);
                self.warm_up = self.engines[free].delay() + 480;
                Source::Engine(free)
            };
        }
    }

    fn sound(&mut self, source: Source, input: f32) -> f32 {
        match source {
            Source::Untouched => input,
            Source::Engine(i) => self.engines[i].process(input),
            Source::Neural => self.neural.as_mut().map_or(input, |n| n.process(input)),
        }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        self.update();
        if self.from == Source::Untouched && self.to == Source::Untouched {
            return;
        }
        for sample in samples {
            let input = if sample.is_finite() { sample.clamp(-4.0, 4.0) } else { 0.0 };
            if self.from == self.to {
                *sample = self.sound(self.to, input);
                continue;
            }
            let old = self.sound(self.from, input);
            let new = self.sound(self.to, input);
            if self.warm_up > 0 {
                self.warm_up -= 1;
            } else {
                self.faded += 1.0 / FADE;
            }
            *sample = old + (new - old) * ease(self.faded);
            if self.faded >= 1.0 {
                self.from = self.to;
            }
        }
    }
}

#[cfg(test)]
mod tests;
