//! Snow that falls behind the words.

use eframe::egui::{Color32, Pos2, Rect, Shape, vec2};

const SNOW: Color32 = Color32::from_rgb(0xec, 0xea, 0xe3);
const FLAKES: usize = 46;

struct Flake {
    /// Within the window, from 0 to 1.
    x: f32,
    y: f32,
    size: f32,
    speed: f32,
    phase: f32,
}

pub struct Sky {
    flakes: Vec<Flake>,
    dice: Dice,
    time: f32,
}

/// Good enough for snow.
pub struct Dice(u32);

impl Dice {
    pub const fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// From 0 to 1.
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f32::from((self.0 >> 16) as u16) / 65_535.0
    }
}

impl Sky {
    pub fn new() -> Self {
        let mut dice = Dice::new(0x9e37_79b9);
        let flakes = (0..FLAKES)
            .map(|_| {
                let big = dice.roll() < 0.22;
                Flake {
                    x: dice.roll(),
                    y: dice.roll(),
                    size: if big { 1.7 } else { 0.6 + dice.roll() * 0.7 },
                    speed: 13.0 + dice.roll() * 20.0,
                    phase: dice.roll() * 6.3,
                }
            })
            .collect();
        Self {
            flakes,
            dice,
            time: 0.0,
        }
    }

    pub fn step(&mut self, window: Rect, seconds: f32) {
        self.time += seconds;
        for flake in &mut self.flakes {
            let sway = (self.time * 0.8 + flake.phase).sin() * 7.0;
            flake.x = (flake.x + sway * seconds / window.width().max(1.0)).rem_euclid(1.0);
            flake.y += flake.speed * seconds / window.height().max(1.0);
            if flake.y > 1.0 {
                flake.y = -0.02;
                flake.x = self.dice.roll();
            }
        }
    }

    /// The flakes above `floor`. They fade out near `words`, where they would
    /// look like stray dots, and just before they reach the floor.
    pub fn shape(&self, window: Rect, floor: f32, words: &[Rect]) -> Shape {
        let flakes = self.flakes.iter().filter_map(|flake| {
            let at: Pos2 = window.min + vec2(flake.x * window.width(), flake.y * window.height());
            let near = words.iter().map(|w| w.distance_to_pos(at)).fold(9.0, f32::min);
            let clear = ((near - 1.0) / 7.0).clamp(0.0, 1.0) * ((floor - 3.0 - at.y) / 14.0).clamp(0.0, 1.0);
            let strength = clear * if flake.size > 1.5 { 0.5 } else { 0.36 };
            (strength > 0.0).then(|| Shape::circle_filled(at, flake.size, SNOW.gamma_multiply(strength)))
        });
        Shape::Vec(flakes.collect())
    }
}
