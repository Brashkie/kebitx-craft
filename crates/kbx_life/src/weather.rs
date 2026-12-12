//! The weather: dry spells and rain, one after the other. Whether the rain
//! is snow, or stays away from a desert, is up to each place.

use kbx_math::Rng;

/// Seconds of a dry spell and of rain: least, and how much more at most.
const DRY: [f32; 2] = [300.0, 600.0];
const WET: [f32; 2] = [100.0, 200.0];
/// Seconds for the sky to change.
const CHANGE: f32 = 15.0;

#[derive(Clone, Debug)]
pub struct Weather {
    /// How hard it rains now, 0..1.
    pub rain: f32,
    raining: bool,
    /// Seconds until it changes; for ever in a client, whose server says.
    left: f32,
    rng: Rng,
}

impl Weather {
    /// A fine day.
    pub fn new(seed: u32) -> Weather {
        let mut w = Weather {
            rain: 0.0,
            raining: false,
            left: 0.0,
            rng: Rng::new(seed ^ 0x7A11),
        };
        w.set(false);
        w
    }

    pub fn raining(&self) -> bool {
        self.raining
    }

    /// Starts or ends the rain; it comes and goes little by little.
    pub fn set(&mut self, raining: bool) {
        self.raining = raining;
        let [least, more] = if raining { WET } else { DRY };
        self.left = least + more * self.rng.unit();
    }

    /// Does as the server says.
    pub fn follow(&mut self, raining: bool) {
        (self.raining, self.left) = (raining, f32::INFINITY);
    }

    pub fn update(&mut self, dt: f32) {
        self.left -= dt;
        if self.left <= 0.0 {
            self.set(!self.raining);
        }
        let step = dt / CHANGE;
        self.rain = if self.raining {
            (self.rain + step).min(1.0)
        } else {
            (self.rain - step).max(0.0)
        };
    }

    /// For the save file: raining, and for how long still.
    pub fn to_text(&self) -> String {
        format!("{},{}", self.raining as u8, self.left as u32)
    }

    /// Takes up what `to_text` gave.
    pub fn resume(&mut self, text: &str) {
        let Some((raining, left)) = text.split_once(',') else {
            return;
        };
        if let Ok(left) = left.trim().parse::<u32>() {
            self.raining = raining.trim() == "1";
            self.rain = self.raining as u8 as f32;
            self.left = left.min(3600) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_comes_and_goes() {
        let mut w = Weather::new(5);
        let (mut wet, mut changes, mut last) = (0, 0, false);
        for _ in 0..40_000 {
            let before = w.rain;
            w.update(0.5);
            assert!(
                (0.0..=1.0).contains(&w.rain) && (w.rain - before).abs() < 0.04,
                "no jumps"
            );
            wet += (w.rain > 0.5) as u32;
            changes += (w.raining() != last) as u32;
            last = w.raining();
        }
        assert!(
            (4_000..20_000).contains(&wet) && changes > 20,
            "{wet} of 40000 wet, {changes} changes"
        );
        w.set(true);
        w.update(60.0);
        let mut again = Weather::new(1);
        again.resume(&w.to_text());
        assert!(again.raining() && again.rain == 1.0 && again.left <= w.left);
        again.resume("nonsense");
        again.follow(false);
        (0..100).for_each(|_| again.update(1000.0));
        assert!(!again.raining(), "a client never changes it on its own");
    }
}
