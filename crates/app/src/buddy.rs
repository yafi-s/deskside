//! How the little one on the dock looks: a handful of squares, posed.
//!
//! What he does and when is decided in `stage.rs`. Here a pose becomes a list
//! of coloured blocks, which the window, the companion next to the mouse and
//! the tests all draw in their own way.

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Vec2, pos2, vec2};

use crate::look::{CLAY, IVORY, NIGHT};

/// One square of his body, in points. Hats and tools are drawn twice as fine.
pub const CELL: f32 = 4.0;
/// From his middle to the end of an arm.
pub const HALF: f32 = 26.0;
pub const TALL: f32 = 54.0;

const CLAY_DARK: Color32 = Color32::from_rgb(0xb9, 0x5f, 0x43);
const SHADOW: Color32 = Color32::from_rgb(0xc7, 0x68, 0x4a);
const BLUSH: Color32 = Color32::from_rgb(0xee, 0x9c, 0x84);

/// Who he is.
struct Kind {
    /// Rows of his body: how far in from the left, and how wide.
    rows: &'static [(f32, f32)],
    /// How tall the body is.
    tall: f32,
    /// A round body has a shadow and cheeks.
    shaded: bool,
    /// Left and right eye: place and size.
    eyes: [(f32, f32); 2],
    eye_tall: f32,
    /// The row his arms start at, and how far they stick out from the edge.
    arms: f32,
    reach: f32,
    legs: [f32; 4],
    hat: &'static [&'static str],
    hat_at: (f32, f32),
}

#[cfg(feature = "claude-character")]
include!("claude.rs");

/// Deskside's own: the round helper from the program's sign, with rosy cheeks
/// and a knitted hat.
#[cfg(not(feature = "claude-character"))]
const KIND: Kind = Kind {
    rows: &[
        (3.5, 5.0),
        (2.5, 7.0),
        (2.0, 8.0),
        (1.5, 9.0),
        (1.0, 10.0),
        (1.0, 10.0),
        (1.0, 10.0),
        (1.0, 10.0),
        (1.0, 10.0),
        (1.0, 10.0),
        (1.5, 9.0),
        (2.0, 8.0),
        (2.5, 7.0),
    ],
    tall: 6.5,
    shaded: true,
    eyes: [(3.75, 2.25), (7.25, 2.25)],
    eye_tall: 1.5,
    arms: 2.5,
    reach: 1.5,
    legs: [3.0, 4.0, 7.0, 8.0],
    hat: &[
        "............bbb.....",
        "...........bBwBb....",
        "...........bwBBb....",
        ".......bbbbbbbb.....",
        ".....bbBBbBBbBBb....",
        "....bBbBBbBBbBBbb...",
        "...bbBBbBBbBBbBBBb..",
        "...bBBbBBbBBbBBbBb..",
        "..bbbbbbbbbbbbbbbbb.",
        "..bBBbBBbBBbBBbBBbb.",
        "...bbbbbbbbbbbbbbb..",
    ],
    hat_at: (0.75, -4.0),
};

const SIGN: &[&str] = &[
    "wwwwwww", "wwkkkww", "wwwwkww", "wwwkkww", "wwwwwww", "wwwkwww", "wwwwwww", "...s...", "...s...", "...s...",
    "...s...",
];
const LAPTOP: &[&str] = &[
    ".gggggggggg.",
    ".gggggggggg.",
    ".ggggwwgggg.",
    ".ggggwwgggg.",
    ".gggggggggg.",
    "dddddddddddd",
];
const GLASS: &[&str] = &[
    "..dddd..",
    ".dccccd.",
    "dccwcccd",
    "dcwccccd",
    "dccccccd",
    ".dccccd.",
    "..dddd..",
    "......ss",
    ".......ss",
    "........ss",
];
const PAPERS: &[&str] = &[
    "..wwwwwwww",
    ".gwwwwwwww",
    ".gwddddwww",
    ".gwwwwwwww",
    ".gwdddddww",
    ".gwwwwwwww",
    ".gwwwwwwww",
    ".gggggggg.",
];
const PARCEL: &[&str] = &[
    "ssssYYssss",
    "ssssYYssss",
    "ssssYYssss",
    "YYYYYYYYYY",
    "ssssYYssss",
    "ssssYYssss",
    "ssssYYssss",
];
const MUG: &[&str] = &["wwwwww..", "wtttwwww", "wwwwww.w", "wwwwwwww", "wwwwww..", ".wwww..."];
const ARROW: &[&str] = &[
    "w........",
    "ww.......",
    "wkw......",
    "wkkw.....",
    "wkkkw....",
    "wkkkkw...",
    "wkkkkkw..",
    "wkkkkkkw.",
    "wkkkkwwww",
    "wkwkkw...",
    "ww.wkkw..",
    "w...ww...",
];
const BUBBLE: &[&str] = &[
    ".wwwwwwwwwww.",
    "wwwwwwwwwwwww",
    "wwkkwkkwkkwww",
    "wwkkwkkwkkwww",
    "wwwwwwwwwwwww",
    ".wwwwwwwwwww.",
    "..ww.........",
    ".w...........",
];
const SNOWBALL: &[&str] = &[".www.", "wwwww", "wwwwo", "wwwoo", ".ooo."];
const HEART: &[&str] = &[".cc.cc.", "ccccccc", "ccccccc", ".ccccc.", "..ccc..", "...c..."];

fn ink(letter: u8) -> Option<Color32> {
    Some(match letter {
        b'B' => Color32::from_rgb(0x5f, 0x97, 0xd0),
        b'b' => Color32::from_rgb(0x28, 0x57, 0x8d),
        b'G' => Color32::from_rgb(0x4f, 0x8f, 0x86),
        b'g' if cfg!(feature = "claude-character") => Color32::from_rgb(0xc9, 0xc6, 0xbb),
        b'g' => Color32::from_rgb(0xb9, 0xc4, 0xba),
        b'w' => IVORY,
        b'o' => Color32::from_rgb(0xc9, 0xc6, 0xbc),
        b'k' => NIGHT,
        b's' => Color32::from_rgb(0xa5, 0x82, 0x5a),
        b'd' => Color32::from_rgb(0x8f, 0x8c, 0x83),
        b'c' => Color32::from_rgb(0xe8, 0x9a, 0x7d),
        b't' => Color32::from_rgb(0x7a, 0x4a, 0x32),
        b'Y' => Color32::from_rgb(0xeb, 0xc4, 0x6a),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Legs {
    #[default]
    Stand,
    /// Which pair of legs is in the air.
    Step(bool),
    /// On the edge of the dock, feet dangling. The value swings them.
    Sit(f32),
    /// On skates, one leg stretched back.
    Glide,
    /// Pulled up during a jump.
    Tuck,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Eyes {
    #[default]
    Open,
    Closed,
    /// Two little arches.
    Happy,
    Wide,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Prop {
    Laptop,
    Sign,
    Glass,
    /// Held high, at a height between 0 and 1.
    Papers,
    /// Falling towards his hands: 0 is up in the air, 1 is caught.
    Parcel(f32),
    Mug,
    Arrow,
    Bubble(u8),
    Doze(f32),
    Heart(f32),
    /// Three snowballs in the air, at this point of their round.
    Juggle(f32),
    Snowball,
}

/// One moment of him.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Figure {
    /// 1 faces right, -1 left.
    pub facing: f32,
    /// How high he is above the ground, in points.
    pub lift: f32,
    /// How far his head is ahead of his feet, in cells.
    pub lean: f32,
    /// Shorter and wider when positive, taller when negative, in cells.
    pub squash: f32,
    /// How far each arm is raised, in cells: left, right.
    pub arms: [f32; 2],
    pub legs: Legs,
    pub eyes: Eyes,
    pub glance: (f32, f32),
    pub prop: Option<Prop>,
}

impl Default for Figure {
    fn default() -> Self {
        Self {
            facing: 1.0,
            lift: 0.0,
            lean: 0.0,
            squash: 0.0,
            arms: [0.0, 0.0],
            legs: Legs::Stand,
            eyes: Eyes::Open,
            glance: (0.0, 0.0),
            prop: None,
        }
    }
}

pub type Block = (Rect, Color32);

struct Blocks(Vec<Block>);

impl Blocks {
    /// In cells, with y going up from the ground.
    fn put(&mut self, x: f32, top: f32, wide: f32, tall: f32, colour: Color32) {
        if wide > 0.0 && tall > 0.0 {
            let rect = Rect::from_min_size(pos2(x, -top) * CELL_VEC, vec2(wide, tall) * CELL);
            self.0.push((rect, colour));
        }
    }

    /// Half a cell for each letter.
    fn sprite(&mut self, rows: &[&str], x: f32, top: f32, mirrored: bool) {
        for (row, line) in rows.iter().zip(0u8..) {
            let wide = row.len();
            for (letter, column) in row.bytes().zip(0usize..) {
                let Some(colour) = ink(letter) else { continue };
                let column = if mirrored { wide - 1 - column } else { column };
                let column = f32::from(u8::try_from(column).unwrap_or(0));
                self.put(x + column / 2.0, top - f32::from(line) / 2.0, 0.5, 0.5, colour);
            }
        }
    }
}

const CELL_VEC: f32 = CELL;

/// His blocks, with the middle of his feet at the origin.
pub fn blocks(figure: &Figure) -> Vec<Block> {
    let mut b = Blocks(Vec::with_capacity(160));
    let f = figure;
    let mirrored = f.facing < 0.0;
    let count = f32::from(u8::try_from(KIND.rows.len()).unwrap_or(6));
    let rows = KIND.tall;
    let up = f.lift / CELL;
    let (leg, blades) = match f.legs {
        Legs::Sit(_) => (0.0, 0.0),
        Legs::Glide => (2.0, 0.5),
        Legs::Tuck => (1.0, 0.0),
        Legs::Stand | Legs::Step(_) => (2.0, 0.0),
    };
    let bottom = up + leg + blades;
    let tall = rows - f.squash;
    let head = bottom + tall;
    // A mirrored figure is the same one with x turned around.
    let side = |x: f32, wide: f32| if mirrored { 6.0 - x - wide } else { x - 6.0 };
    let lean_at = |height: f32| (f.lean * f.facing * (height - bottom).max(0.0) / rows * 2.0).round() / 2.0;

    match f.legs {
        Legs::Stand => {
            for x in KIND.legs {
                b.put(side(x, 1.0), bottom, 1.0, 2.0, CLAY);
            }
        }
        Legs::Step(first) => {
            for (x, one) in KIND.legs.into_iter().zip([true, false, true, false]) {
                let tall = if one == first { 1.0 } else { 2.0 };
                b.put(side(x, 1.0), bottom, 1.0, tall, CLAY);
            }
        }
        Legs::Sit(swing) => {
            for (x, one) in KIND.legs.into_iter().zip([1.0, -1.0, 1.0, -1.0]) {
                b.put(side(x, 1.0), up, 1.0, 1.5 + 0.5 * (swing * one).max(0.0), CLAY);
            }
        }
        Legs::Tuck => {
            for x in KIND.legs {
                b.put(side(x, 1.0), bottom, 1.0, 1.0, CLAY);
            }
        }
        Legs::Glide => {
            let skate = ink(b'w').unwrap_or(IVORY);
            for x in [KIND.legs[2] - 1.0, KIND.legs[3] - 0.5] {
                b.put(side(x, 1.0), bottom, 1.0, 1.5, CLAY);
                b.put(side(x, 1.0), up + 1.0, 1.0, 0.5, skate);
                b.put(side(x - 0.25, 2.0), up + 0.5, 2.0, 0.5, ink(b'd').unwrap_or(IVORY));
            }
            // The other leg, stretched out behind him.
            b.put(side(0.5, 2.5), bottom + 1.0, 2.5, 1.0, CLAY_DARK);
            b.put(side(-0.5, 1.0), bottom + 1.0, 1.0, 1.0, skate);
            b.put(side(-1.0, 0.5), bottom + 1.5, 0.5, 2.0, ink(b'd').unwrap_or(IVORY));
        }
    }

    let wider = f.squash.max(0.0) * 0.5;
    for (&(x, wide), row) in KIND.rows.iter().zip(0u8..) {
        let top = head - f32::from(row) * tall / count;
        let x = side(x, wide) + lean_at(top) - wider;
        let wide = wide + 2.0 * wider;
        b.put(x, top, wide, tall / count + 0.02, CLAY);
        if KIND.shaded {
            // The light comes from the upper left.
            let low = f32::from(row) + 3.0 >= count;
            b.put(x + wide - 1.0, top, 1.0, tall / count + 0.02, SHADOW);
            if low {
                b.put(x + 1.0, top, wide - 1.0, tall / count + 0.02, SHADOW);
            }
        }
    }
    let edge = KIND.rows[KIND.rows.len() / 2];
    for (arm, raised) in f.arms.into_iter().enumerate() {
        let right = (arm == 1) != mirrored;
        let top = head - KIND.arms + raised;
        let x = if right { edge.0 + edge.1 } else { edge.0 - KIND.reach } - 6.0;
        // The body turns around with him, the arms stay on their sides.
        let outward = if right { wider } else { -wider };
        b.put(x + lean_at(top) + outward, top, KIND.reach, 2.0, CLAY);
    }

    if KIND.shaded {
        for x in [2.25, 8.25] {
            let place = side(x, 1.5) + lean_at(head) + f.glance.0;
            b.put(place, head - KIND.eyes[0].1 - KIND.eye_tall, 1.5, 0.75, BLUSH);
        }
    }
    for (x, y) in KIND.eyes {
        let x = side(x, 1.0) + lean_at(head) + f.glance.0;
        let top = head - y - f.glance.1;
        let tall = KIND.eye_tall;
        match f.eyes {
            Eyes::Open => b.put(x, top, 1.0, tall, NIGHT),
            Eyes::Wide => b.put(x - 0.25, top + 0.25, 1.5, tall + 0.5, NIGHT),
            Eyes::Closed => b.put(x, top - tall / 2.0, 1.0, 0.5, NIGHT),
            Eyes::Happy => {
                b.put(x, top, 1.0, 0.5, NIGHT);
                b.put(x - 0.5, top - 0.5, 0.5, 0.5, NIGHT);
                b.put(x + 1.0, top - 0.5, 0.5, 0.5, NIGHT);
            }
        }
    }
    let (hat_x, hat_y) = KIND.hat_at;
    let hat_wide = f32::from(u8::try_from(KIND.hat[0].len()).unwrap_or(18)) / 2.0;
    b.sprite(KIND.hat, side(hat_x, hat_wide) + lean_at(head), head - hat_y, mirrored);
    if let Some(prop) = f.prop {
        tool(&mut b, prop, f, bottom, head);
    }
    b.0
}

fn tool(b: &mut Blocks, prop: Prop, f: &Figure, bottom: f32, head: f32) {
    let mirrored = f.facing < 0.0;
    let ahead = |x: f32, wide: f32| if mirrored { -x - wide } else { x };
    match prop {
        Prop::Laptop => b.sprite(LAPTOP, -3.0, bottom + 1.0, false),
        Prop::Sign => b.sprite_big(SIGN, -12.0, head + 5.0),
        Prop::Glass => b.sprite(GLASS, ahead(2.0, 5.0), head + 0.5 - f.glance.1, !mirrored),
        Prop::Papers => b.sprite(PAPERS, ahead(3.0, 5.0), head - 1.0, mirrored),
        Prop::Parcel(fall) => b.sprite(PARCEL, -2.5, head + 4.0 + (1.0 - fall) * 16.0, false),
        Prop::Mug => b.sprite(MUG, ahead(4.0, 4.0), head - 1.5 + f.arms[1].max(0.0) * 0.5, mirrored),
        Prop::Arrow => b.sprite(ARROW, ahead(6.0, 4.5), head + 1.0, false),
        Prop::Bubble(dots) => {
            b.sprite(BUBBLE, 5.0, head + 5.0, false);
            // Dots that are not there yet are covered again.
            for hidden in dots..3 {
                b.put(6.0 + f32::from(hidden) * 1.5, head + 4.0, 1.0, 1.0, IVORY);
            }
        }
        Prop::Doze(time) => {
            for (n, size) in [(0.0, 0.5), (1.0, 0.75), (2.0, 1.0)] {
                let rise = (time * 0.35 + n / 3.0).fract();
                let (x, y) = (5.0 + rise * 4.0 + (rise * 9.0).sin() * 0.5, head + rise * 7.0);
                let colour = IVORY.gamma_multiply((1.0 - rise) * 0.9);
                // A small z.
                let size = size * 0.8;
                b.put(x, y, 3.0 * size, size, colour);
                for (across, down) in [(2.0, 1.0), (1.0, 2.0), (0.0, 3.0)] {
                    b.put(x + across * size, y - down * size, size, size, colour);
                }
                b.put(x, y - 4.0 * size, 3.0 * size, size, colour);
            }
        }
        Prop::Heart(rise) => b.sprite(HEART, -1.75 + (rise * 7.0).sin(), head + 5.5 + rise * 5.0, false),
        Prop::Juggle(turn) => {
            for n in [0.0, 1.0, 2.0] {
                let at = (turn + n / 3.0).fract();
                let (x, y) = if at < 0.7 {
                    let over = at / 0.7;
                    (-7.0 + 14.0 * over, head + 1.0 + 26.0 * over * (1.0 - over))
                } else {
                    (7.0 - 14.0 * (at - 0.7) / 0.3, head - 3.0)
                };
                b.sprite(SNOWBALL, x - 1.25, y, false);
            }
        }
        Prop::Snowball => b.sprite(SNOWBALL, ahead(5.0, 2.5), head - 2.0, false),
    }
}

impl Blocks {
    fn sprite_big(&mut self, rows: &[&str], x: f32, top: f32) {
        for (row, line) in rows.iter().zip(0u8..) {
            for (letter, column) in row.bytes().zip(0u8..) {
                if let Some(colour) = ink(letter) {
                    self.put(x + f32::from(column), top - f32::from(line), 1.0, 1.0, colour);
                }
            }
        }
    }
}

/// Turns blocks into one shape whose squares fall exactly on the screen's
/// pixels.
pub fn paint(painter: &Painter, feet: Pos2, blocks: &[Block]) {
    let scale = painter.pixels_per_point();
    let snap = |v: f32| (v * scale).round() / scale;
    let mut mesh = Mesh::default();
    for (rect, colour) in blocks {
        let (a, b) = (feet + rect.min.to_vec2(), feet + rect.max.to_vec2());
        let rect = Rect::from_min_max(pos2(snap(a.x), snap(a.y)), pos2(snap(b.x), snap(b.y)));
        mesh.add_colored_rect(rect, *colour);
    }
    painter.add(mesh);
}

/// A snowman he builds himself: up to three balls, and then a face.
pub fn snowman(done: u8) -> Vec<Block> {
    const BIG: &[&str] = &[
        "..wwwww..",
        ".wwwwwww.",
        "wwwwwwwww",
        "wwwwwwwwo",
        "wwwwwwwoo",
        ".wwwwwoo.",
        "..ooooo..",
    ];
    const MIDDLE: &[&str] = &[".wwwww.", "wwwwwww", "wwwwwwo", "wwwwwoo", ".ooooo."];
    const HEAD: &[&str] = &[".wwww.", "wkwwkw", "wwYYYo", "wwwwoo", ".oooo."];
    const SCARF: &[&str] = &["cccccc", "....cc", "....cc"];
    let mut b = Blocks(Vec::new());
    if done > 0 {
        b.sprite(BIG, -2.25, 3.5, false);
    }
    if done > 1 {
        b.sprite(MIDDLE, -1.75, 5.5, false);
    }
    if done > 2 {
        b.sprite(HEAD, -1.5, 7.5, false);
        b.sprite(SCARF, -1.5, 5.5, false);
    }
    b.0
}

/// The same figure for a picture of its own, on a transparent ground: colours
/// by row, and the width.
#[cfg(any(windows, test))]
pub fn picture(blocks: &[Block], scale: f32, size: (usize, usize), feet: Vec2) -> Vec<Color32> {
    let mut pixels = vec![Color32::TRANSPARENT; size.0 * size.1];
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the picture"
    )]
    let place = |v: f32, most: usize| (v.round().max(0.0) as usize).min(most);
    for (rect, colour) in blocks {
        let (a, b) = ((rect.min + feet) * scale, (rect.max + feet) * scale);
        for y in place(a.y, size.1)..place(b.y, size.1) {
            for x in place(a.x, size.0)..place(b.x, size.0) {
                pixels[y * size.0 + x] = *colour;
            }
        }
    }
    pixels
}
