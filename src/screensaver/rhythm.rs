//! **Rhythm**: what the screensaver hears in a song, and when photos change to
//! it. Pure: samples in, moments out. `soundtrack.rs` decodes and plays.
//!
//! [`Rhythm::hear`] finds the beats (spectral flux, the tempo round every
//! moment, then the best chain of beats, after Ellis 2007) and how lively the
//! song is at every moment. [`Conductor`] plans the changes on strong beats,
//! more of them where the song is lively, and says on every frame whether the
//! next photo is due.

use std::collections::HashMap;

use rustfft::{num_complex::Complex, FftPlanner};

/// At about 11 kHz: a window of 93 ms every 12 ms.
const WINDOW: usize = 1024;
const HOP: usize = 128;
const BANDS: usize = 24;
/// Seconds between two beats, from 200 to 40 a minute, and the likeliest.
const BEAT: (f64, f64) = (0.3, 1.5);
const USUAL_BEAT: f64 = 0.55;
/// How much an uneven beat costs against a strong onset.
const EVENNESS: f64 = 100.0;
/// Seconds between two values of `Rhythm::life`.
const LIFE_STEP: f64 = 0.5;
/// A photo that is late may still come this long after a beat.
const ON_THE_BEAT: f64 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Beat {
    at: f64,
    /// Against the beats round it, 0 to 1.
    strength: f64,
}

/// One song as the screensaver hears it. All times in seconds.
#[derive(Clone, Debug)]
pub(super) struct Rhythm {
    beats: Vec<Beat>,
    /// 0 quiet and sparse, 0.5 usual for this song, 1 loud and busy.
    life: Vec<f64>,
    length: f64,
}

impl Rhythm {
    /// `samples` is one channel at `rate` a second, about 11,000.
    pub(super) fn hear(samples: &[f32], rate: f64) -> Self {
        let length = samples.len() as f64 / rate;
        let frames = rate / HOP as f64;
        let (flux, loudness) = flux_and_loudness(samples, rate);
        let life = liveliness(&flux, &loudness, frames);
        let onsets = onsets(&flux, frames);
        let periods = beat_periods(&onsets, frames);
        let chain = beat_chain(&onsets, &periods);
        let time = |frame: usize| (frame * HOP + WINDOW / 2) as f64 / rate;
        let beats = chain
            .iter()
            .enumerate()
            .map(|(index, &frame)| {
                let near = index.saturating_sub(4)..(index + 5).min(chain.len());
                let strongest = near
                    .map(|other| onsets[chain[other]])
                    .fold(f64::EPSILON, f64::max);
                Beat {
                    at: time(frame),
                    strength: (onsets[frame] / strongest).clamp(0.0, 1.0),
                }
            })
            .collect();
        Self {
            beats,
            life,
            length,
        }
    }

    /// The usual time between two beats.
    fn beat_length(&self) -> Option<f64> {
        let gaps = self.beats.windows(2).map(|pair| pair[1].at - pair[0].at);
        median(gaps.collect())
    }

    fn life_at(&self, at: f64) -> f64 {
        let place = (at / LIFE_STEP).max(0.0);
        let index = place as usize;
        match (self.life.get(index), self.life.get(index + 1)) {
            (Some(a), Some(b)) => a + (b - a) * place.fract(),
            _ => self.life.last().copied().unwrap_or(0.5),
        }
    }

    /// The beats a photo changes on: one every `typical` seconds over the
    /// whole song, twice as many where it is lively, half where it is calm.
    fn changes(&self, typical: f64, shortest: f64) -> Vec<f64> {
        let wanted = (self.length / typical).max(1.0);
        let mut scale = 1.0;
        let mut best = Vec::new();
        // Strong beats and lively parts pull the count off, so measure it.
        for _ in 0..5 {
            let found = self.walk(typical * scale, shortest);
            let count = found.len() as f64;
            let closer = |list: &Vec<f64>| (list.len() as f64 - wanted).abs();
            if best.is_empty() || closer(&found) < closer(&best) {
                best = found;
            }
            scale = (scale * count.max(1.0) / wanted).clamp(0.2, 5.0);
        }
        best
    }

    fn walk(&self, typical: f64, shortest: f64) -> Vec<f64> {
        let mut found = Vec::new();
        let mut last = 0.0;
        loop {
            let want = (typical * 2.0_f64.powf(1.0 - 2.0 * self.life_at(last))).max(shortest);
            let from = last + (want * 0.6).max(shortest);
            let first = self.beats.partition_point(|beat| beat.at < from);
            let score = |beat: &Beat| beat.strength - ((beat.at - last) / want).ln().abs();
            let Some(next) = self.beats[first..]
                .iter()
                .enumerate()
                .take_while(|(index, beat)| *index == 0 || beat.at <= last + want * 1.6)
                .max_by(|(_, a), (_, b)| score(a).total_cmp(&score(b)))
                .map(|(_, beat)| beat.at)
            else {
                return found;
            };
            found.push(next);
            last = next;
        }
    }
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

/// Per frame: how much sound began, and how loud it is (dB).
fn flux_and_loudness(samples: &[f32], rate: f64) -> (Vec<f64>, Vec<f64>) {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let hann: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
        .collect();
    // Even steps in pitch, so a piano counts as much as a drum.
    let edge = |band: usize| {
        let pitch = 60.0 * (5000.0_f64 / 60.0).powf(band as f64 / BANDS as f64);
        ((pitch * WINDOW as f64 / rate) as usize).min(WINDOW / 2)
    };
    let mut scratch = vec![Complex::default(); fft.get_inplace_scratch_len()];
    let mut history: [[f64; BANDS]; 2] = [[0.0; BANDS]; 2];
    let (mut flux, mut loudness) = (Vec::new(), Vec::new());
    for (frame, window) in samples.windows(WINDOW).step_by(HOP).enumerate() {
        let mut bins: Vec<Complex<f32>> = window
            .iter()
            .zip(&hann)
            .map(|(sample, weight)| Complex::new(sample * weight, 0.0))
            .collect();
        fft.process_with_scratch(&mut bins, &mut scratch);
        let bands: [f64; BANDS] = std::array::from_fn(|band| {
            let (from, to) = (edge(band), edge(band + 1).max(edge(band) + 1));
            let power: f32 = bins[from..to].iter().map(Complex::norm_sqr).sum();
            (1.0 + 10.0 * f64::from(power).sqrt()).ln()
        });
        let began: f64 = bands
            .iter()
            .zip(&history[0])
            .map(|(now, before)| (now - before).max(0.0))
            .sum();
        flux.push(if frame < 2 { 0.0 } else { began });
        history = [history[1], bands];
        let power = window.iter().map(|s| f64::from(s * s)).sum::<f64>() / WINDOW as f64;
        loudness.push(10.0 * (power + 1e-8).log10());
    }
    (flux, loudness)
}

/// The mean of the values up to `reach` away, for every value.
fn smooth(values: &[f64], reach: usize) -> Vec<f64> {
    let mut sums = vec![0.0; values.len() + 1];
    for (index, value) in values.iter().enumerate() {
        sums[index + 1] = sums[index] + value;
    }
    (0..values.len())
        .map(|index| {
            let (from, to) = (
                index.saturating_sub(reach),
                (index + reach + 1).min(values.len()),
            );
            (sums[to] - sums[from]) / (to - from) as f64
        })
        .collect()
}

/// The flux above its surroundings, in standard deviations. All zero for
/// silence.
fn onsets(flux: &[f64], frames: f64) -> Vec<f64> {
    let around = smooth(flux, (frames * 0.5) as usize);
    let above: Vec<f64> = flux
        .iter()
        .zip(&around)
        .map(|(now, mean)| (now - mean).max(0.0))
        .collect();
    let above = smooth(&smooth(&above, 1), 1);
    let count = above.len().max(1) as f64;
    let mean = above.iter().sum::<f64>() / count;
    let spread = (above.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / count).sqrt();
    if spread < 1e-3 {
        return vec![0.0; above.len()];
    }
    above.iter().map(|value| value / spread).collect()
}

fn liveliness(flux: &[f64], loudness: &[f64], frames: f64) -> Vec<f64> {
    let reach = (frames * 2.0) as usize;
    // Against the song's own middle; `least` keeps an even song even.
    let level = |values: &[f64], least: f64| -> Vec<f64> {
        let calm = smooth(&smooth(values, reach), reach / 2);
        let mut sorted = calm.clone();
        sorted.sort_by(f64::total_cmp);
        let at = |part: f64| sorted[((sorted.len() - 1) as f64 * part) as usize];
        if sorted.is_empty() {
            return calm;
        }
        let (middle, span) = (at(0.5), (at(0.9) - at(0.1)).max(least));
        calm.iter()
            .map(|value| (0.5 + (value - middle) / span).clamp(0.0, 1.0))
            .collect()
    };
    let usual_flux = flux.iter().sum::<f64>() / flux.len().max(1) as f64;
    let (busy, loud) = (
        level(flux, (usual_flux * 0.5).max(1e-3)),
        level(loudness, 10.0),
    );
    let step = frames * LIFE_STEP;
    (0..)
        .map(|index| (f64::from(index) * step) as usize)
        .take_while(|frame| *frame < busy.len())
        .map(|frame| 0.5 * (busy[frame] + loud[frame]))
        .collect()
}

/// Frames between two beats, for every frame: songs speed up and slow down.
fn beat_periods(onsets: &[f64], frames: f64) -> Vec<f64> {
    let lags = (BEAT.0 * frames) as usize..=(BEAT.1 * frames) as usize;
    let (window, step) = ((frames * 8.0) as usize, (frames * 2.0) as usize);
    let alike = |from: usize, lag: usize| -> f64 {
        let to = (from + window).min(onsets.len());
        (from + lag..to)
            .map(|index| onsets[index] * onsets[index - lag])
            .sum()
    };
    let normal = |mut row: Vec<f64>| {
        let most = row.iter().copied().fold(1e-9, f64::max);
        row.iter_mut().for_each(|value| *value /= most);
        row
    };
    let rows: Vec<Vec<f64>> = (0..onsets.len().max(1))
        .step_by(step)
        .map(|from| {
            normal(
                lags.clone()
                    .map(|lag| alike(from, lag) + 0.5 * alike(from, lag * 2))
                    .collect(),
            )
        })
        .collect();
    let whole = normal(
        (0..lags.clone().count())
            .map(|lag| rows.iter().map(|row| row[lag]).sum())
            .collect(),
    );
    let best: Vec<f64> = rows
        .iter()
        .map(|row| {
            lags.clone()
                .enumerate()
                .map(|(index, lag)| {
                    let away = (lag as f64 / frames / USUAL_BEAT).log2();
                    let likely = (-0.5 * (away / 0.9).powi(2)).exp();
                    (lag, (row[index] + whole[index]) * likely)
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(USUAL_BEAT * frames, |(lag, _)| lag as f64)
        })
        .collect();
    (0..onsets.len())
        .map(|frame| {
            // A row describes the middle of its window.
            let row = frame.saturating_sub(window / 2) / step;
            best[row.min(best.len() - 1)]
        })
        .collect()
}

/// The frames of the beats: the chain of strong onsets that is most even.
fn beat_chain(onsets: &[f64], periods: &[f64]) -> Vec<usize> {
    if onsets.iter().all(|value| *value == 0.0) {
        return Vec::new();
    }
    let mut score = vec![0.0; onsets.len()];
    let mut before: Vec<Option<usize>> = vec![None; onsets.len()];
    for frame in 0..onsets.len() {
        let period = periods[frame];
        let from = frame.saturating_sub((period * 2.0) as usize);
        let to = (frame + 1).saturating_sub((period * 0.5) as usize);
        let best = (from..to)
            .map(|other| {
                let uneven = ((frame - other) as f64 / period).ln();
                (other, score[other] - EVENNESS * uneven * uneven)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, value)| *value > 0.0);
        score[frame] = onsets[frame] + best.map_or(0.0, |(_, value)| value);
        before[frame] = best.map(|(other, _)| other);
    }
    let tail = onsets
        .len()
        .saturating_sub(periods[onsets.len() - 1] as usize * 2);
    let mut at = (tail..onsets.len()).max_by(|a, b| score[*a].total_cmp(&score[*b]));
    let mut chain = Vec::new();
    while let Some(frame) = at {
        chain.push(frame);
        at = before[frame];
    }
    chain.reverse();
    chain
}

/// How often photos change to music.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pace {
    /// Seconds between two changes, over a whole song.
    pub typical: f64,
    shortest: f64,
    /// The photos do not set the pace, so a fast song may go faster.
    free: bool,
}

impl Pace {
    /// Spread `photos` still to come over `music` seconds, as far as that is
    /// pleasant: `tiles` change one at a time, so they may follow faster than
    /// photos that fill the screen.
    pub(super) fn fit(tiles: bool, photos: usize, music: f64) -> Self {
        let (least, most, shortest) = if tiles {
            (1.2, 4.0, 0.6)
        } else {
            (3.5, 8.0, 1.5)
        };
        let even = music / photos.max(1) as f64;
        Self {
            typical: even.clamp(least, most),
            shortest,
            free: !(least..=most).contains(&even),
        }
    }

    /// Waves through the honeycomb: only the music sets their pace. Spread
    /// over a song they would be so far apart that the comb seems to stand
    /// still.
    pub(super) fn waves() -> Self {
        Self {
            typical: 2.8,
            shortest: 1.6,
            free: true,
        }
    }
}

/// What the music asks for on this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Moment {
    /// Show the next photo now, if it is loaded.
    pub change: bool,
    /// How long that photo stays, and how long it takes to appear (seconds).
    pub hold: f64,
    pub transition: f64,
    /// The speed of everything that floats or flies: 0.6 calm, 1.5 lively,
    /// and more or less with the song's own tempo.
    pub flow: f64,
}

#[derive(Clone, Copy, Debug)]
struct Change {
    /// The transition starts here and is halfway on the beat.
    start: f64,
    lead: f64,
    hold: f64,
    transition: f64,
}

struct Part {
    rhythm: Rhythm,
    changes: Vec<Change>,
    /// Of its beat, against a usual song.
    speed: f64,
}

/// Turns where the music is into photo changes.
pub(super) struct Conductor {
    pace: Pace,
    /// The user's longest transition, and whether its middle is what one sees.
    transition: f64,
    halfway: bool,
    songs: HashMap<usize, Part>,
    at: (usize, f64),
    waiting: Option<Change>,
    shown: usize,
}

impl Conductor {
    pub(super) fn new(pace: Pace, transition: f64, halfway: bool) -> Self {
        Self {
            pace,
            transition,
            halfway,
            songs: HashMap::new(),
            at: (0, f64::NEG_INFINITY),
            waiting: None,
            shown: 0,
        }
    }

    pub(super) fn learn(&mut self, song: usize, rhythm: Rhythm) {
        let slowness = rhythm
            .beat_length()
            .map_or(1.0, |beat| (beat / USUAL_BEAT).clamp(0.75, 1.35));
        let typical = self.pace.typical * if self.pace.free { slowness } else { 1.0 };
        let beats = rhythm.changes(typical, self.pace.shortest);
        let ends = beats.iter().copied().skip(1).chain([rhythm.length]);
        let changes = beats
            .iter()
            .zip(ends)
            .map(|(&beat, end)| {
                let hold = (end - beat).max(self.pace.shortest);
                let transition = self.transition.min(hold * 0.6).max(0.2);
                let lead = if self.halfway { transition / 2.0 } else { 0.0 };
                Change {
                    start: beat - lead,
                    lead,
                    hold,
                    transition,
                }
            })
            .collect();
        let part = Part {
            rhythm,
            changes,
            speed: 1.0 / slowness,
        };
        self.songs.insert(song, part);
    }

    /// `position` is what one hears now, `shown` how many photos have changed
    /// so far. `None` while the song is not known or has no beat.
    pub(super) fn now(&mut self, song: usize, position: f64, shown: usize) -> Option<Moment> {
        if self.shown != shown {
            self.shown = shown;
            self.waiting = None;
        }
        // Another song, or the same one again.
        if song != self.at.0 || position < self.at.1 - 1.0 {
            self.at = (song, f64::NEG_INFINITY);
            self.waiting = None;
        }
        let part = self.songs.get(&song)?;
        if part.changes.is_empty() {
            return None;
        }
        let passed = part
            .changes
            .partition_point(|change| change.start <= position);
        if let Some(latest) = passed.checked_sub(1).map(|index| part.changes[index]) {
            if latest.start > self.at.1 {
                self.waiting = Some(latest);
            }
        }
        self.at.1 = self.at.1.max(position);
        let on_beat = |lead: f64| {
            let beats = &part.rhythm.beats;
            let passed = beats.partition_point(|beat| beat.at - lead <= position);
            passed > 0 && position - (beats[passed - 1].at - lead) < ON_THE_BEAT
        };
        let change = self.waiting.filter(|change| on_beat(change.lead));
        Some(Moment {
            change: change.is_some(),
            hold: change.map_or(self.pace.typical, |change| change.hold),
            transition: change.map_or(self.transition, |change| change.transition),
            flow: (0.6 + 0.9 * part.rhythm.life_at(position)) * part.speed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 11025.0;

    /// Short struck notes at `times`, each as loud as `loud` says.
    fn song(length: f64, times: &[f64], loud: impl Fn(f64) -> f64) -> Rhythm {
        let mut samples = vec![0.0f32; (length * RATE) as usize];
        for (index, &time) in times.iter().enumerate() {
            let pitch = [220.0, 277.0, 330.0, 440.0][index % 4];
            let from = (time * RATE) as usize;
            for (offset, sample) in samples[from..].iter_mut().take(4000).enumerate() {
                let t = offset as f64 / RATE;
                let note = (std::f64::consts::TAU * pitch * t).sin() * (-t * 9.0).exp();
                *sample += (note * 0.5 * loud(time)) as f32;
            }
        }
        Rhythm::hear(&samples, RATE)
    }

    fn every(step: f64, from: f64, to: f64) -> Vec<f64> {
        let count = ((to - from) / step) as usize;
        (0..count).map(|i| from + i as f64 * step).collect()
    }

    fn off(at: f64, times: &[f64]) -> f64 {
        times
            .iter()
            .map(|time| (time - at).abs())
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn photos_change_on_the_beat() {
        for step in [0.4, 0.5, 0.75] {
            let times = every(step, 1.0, 60.0);
            let rhythm = song(61.0, &times, |_| 1.0);
            let changes = rhythm.changes(4.0, 1.5);
            assert!((12..=18).contains(&changes.len()), "{}", changes.len());
            for change in changes {
                assert!(off(change, &times) < 0.04, "{step}: {change}");
            }
        }
    }

    #[test]
    fn a_lively_part_changes_photos_faster_than_a_calm_one() {
        // A minute of slow soft notes, then a minute of fast loud ones.
        let mut times = every(1.0, 0.5, 60.0);
        times.extend(every(0.4, 60.0, 119.0));
        let rhythm = song(120.0, &times, |at| if at < 60.0 { 0.15 } else { 1.0 });
        let changes = rhythm.changes(4.0, 1.5);
        let calm = changes.iter().filter(|at| **at < 60.0).count();
        let lively = changes.len() - calm;
        assert!(lively as f64 > calm as f64 * 1.8, "{calm} then {lively}");
        assert!(rhythm.life_at(90.0) > rhythm.life_at(30.0) + 0.3);
    }

    #[test]
    fn silence_has_no_beat_and_the_clock_takes_over() {
        for samples in [vec![0.0; 110_250], Vec::new()] {
            let mut conductor = Conductor::new(Pace::fit(false, 10, 10.0), 0.9, true);
            conductor.learn(0, Rhythm::hear(&samples, RATE));
            assert_eq!(conductor.now(0, 1.0, 0), None);
        }
    }

    #[test]
    fn the_photos_are_spread_over_the_music_while_that_is_pleasant() {
        // (tiles, photos, music, seconds)
        for (tiles, photos, music, seconds) in [
            (false, 48, 240.0, 5.0),
            (false, 5000, 240.0, 3.5),
            (false, 3, 240.0, 8.0),
            (false, 0, 240.0, 8.0),
            (true, 120, 240.0, 2.0),
            (true, 5000, 240.0, 1.2),
            (true, 10, 240.0, 4.0),
        ] {
            assert_eq!(Pace::fit(tiles, photos, music).typical, seconds);
        }
    }

    /// Plays at 60 frames a second and returns when a photo changed.
    fn play(conductor: &mut Conductor, song: usize, from: f64, to: f64, late: f64) -> Vec<f64> {
        let mut changes = Vec::new();
        let mut shown = conductor.shown;
        for frame in 0..((to - from) * 60.0) as usize {
            let at = from + frame as f64 / 60.0;
            let moment = conductor.now(song, at, shown);
            if at >= late && moment.is_some_and(|moment| moment.change) {
                changes.push(at + moment.unwrap().transition / 2.0);
                shown += 1;
            }
        }
        changes
    }

    #[test]
    fn a_transition_is_halfway_on_the_beat_and_a_late_photo_waits_for_the_next() {
        let times = every(0.5, 1.0, 60.0);
        let mut conductor = Conductor::new(Pace::fit(false, 15, 60.0), 0.9, true);
        conductor.learn(0, song(61.0, &times, |_| 1.0));
        let changes = play(&mut conductor, 0, 0.0, 30.0, 0.0);
        assert!((5..=10).contains(&changes.len()), "{changes:?}");
        for change in &changes {
            assert!(off(*change, &times) < 0.06, "{change}");
        }
        // The song starts again; its first photo is not loaded until later.
        let late = changes[0] + 0.3;
        let again = play(&mut conductor, 0, 0.0, 12.0, late);
        assert!(again[0] > changes[0] && again[0] < late + 1.1, "{again:?}");
        // It may begin up to `ON_THE_BEAT` late.
        assert!(off(again[0], &times) < 0.16, "{again:?}");
    }

    #[test]
    fn a_song_that_is_not_known_yet_leaves_the_clock_in_charge() {
        let mut conductor = Conductor::new(Pace::fit(false, 15, 60.0), 0.9, true);
        conductor.learn(0, song(31.0, &every(0.5, 1.0, 30.0), |_| 1.0));
        assert!(conductor.now(0, 5.0, 0).is_some());
        assert_eq!(conductor.now(1, 0.1, 0), None);
    }
}
