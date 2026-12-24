//! What the little one on the dock does, and when.
//!
//! He acts out what Claude is really doing: he types while a command runs,
//! carries papers while files change, and looks through a glass while Claude
//! looks around. When something takes long he skates, juggles, drinks cocoa or
//! builds a snowman. He is only there while Claude is on this PC, so seeing
//! him means someone is connected.
//!
//! Words always win: he never stands in front of a line of text. He moves
//! aside, or ducks behind the dock when there is no room.

use deskside_host::feed::Icon;
use eframe::egui::{Color32, CursorIcon, Id, Painter, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::buddy::{self, Eyes, Figure, HALF, Legs, Prop, TALL};
use crate::look::{CLAY, IVORY};
use crate::sky::Dice;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    /// Nobody is connected.
    Quiet,
    /// Someone asks to connect; he peeks around the corner.
    Knock,
    Idle,
    Working(Icon),
    Asking,
}

/// Something just happened that he reacts to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cheer {
    /// The friend said yes.
    Yes,
    No,
    /// One more thing is finished.
    Step,
    /// The friend clicked on him.
    Poke(u8),
}

impl Cheer {
    const fn lasts(self) -> f32 {
        match self {
            Self::Yes => 1.3,
            Self::No => 1.1,
            Self::Step => 0.4,
            Self::Poke(_) => 1.4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Away,
    /// On his way to his place.
    Come,
    Peek,
    Ask,
    /// The thing that fits what Claude does.
    Work(Icon),
    Skate,
    Juggle,
    Cocoa,
    Build,
    Sit,
    Doze,
    /// Catches a snowflake.
    Catch,
    Leave,
}

struct Spark {
    at: Pos2,
    speed: Vec2,
    age: f32,
    colour: Color32,
}

pub struct Stage {
    time: f32,
    scene: Scene,
    act: Act,
    /// When this act began, and how long it should last.
    since: f32,
    lasts: f32,
    x: f32,
    facing: f32,
    /// The free stretch of the dock around his place.
    free: (f32, f32),
    seat: Option<f32>,
    /// How far he has ducked behind the dock, from 0 to 1.
    sunk: f32,
    cheer: Option<(Cheer, f32)>,
    sparks: Vec<Spark>,
    /// Where he has just skated, and when.
    trail: Vec<(f32, f32)>,
    /// His snowman: where it is, and when each ball was put down.
    built: Option<(f32, f32)>,
    pokes: u8,
    dice: Dice,
    calm: bool,
    width: f32,
}

impl Stage {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            scene: Scene::Quiet,
            act: Act::Away,
            since: 0.0,
            lasts: 0.0,
            x: 0.0,
            facing: -1.0,
            free: (0.0, 0.0),
            seat: None,
            sunk: 0.0,
            cheer: None,
            sparks: Vec::new(),
            trail: Vec::new(),
            built: None,
            pokes: 0,
            dice: Dice::new(0x5bd1_e995),
            calm: false,
            width: 400.0,
        }
    }

    pub fn cheer(&mut self, cheer: Cheer) {
        if self.act == Act::Away || self.calm {
            return;
        }
        // A finished step is a small thing and does not cut off a big one.
        let big = self.cheer.is_some_and(|(old, _)| old != Cheer::Step);
        if cheer == Cheer::Step && (big || self.act == Act::Skate) {
            return;
        }
        self.cheer = Some((cheer, self.time));
        if matches!(cheer, Cheer::Yes) {
            self.burst(14);
        }
    }

    fn burst(&mut self, many: u8) {
        for _ in 0..many {
            let speed = vec2((self.dice.roll() - 0.5) * 150.0, -90.0 - self.dice.roll() * 90.0);
            let colour = [
                CLAY,
                IVORY,
                Color32::from_rgb(0xeb, 0xc4, 0x6a),
                Color32::from_rgb(0x8f, 0xb8, 0xdc),
            ][usize::from(
                self.pokes
                    .wrapping_add(many)
                    .wrapping_add((self.dice.roll() * 4.0) as u8)
                    % 4,
            )];
            self.sparks.push(Spark {
                at: pos2(self.x, -40.0),
                speed,
                age: 0.0,
                colour,
            });
        }
    }

    fn begin(&mut self, act: Act, lasts: f32) {
        self.act = act;
        self.since = self.time;
        self.lasts = lasts;
    }

    fn passed(&self) -> f32 {
        self.time - self.since
    }

    /// Moves him by one frame. `words` are the lines of text and `dock` is
    /// where the dock is now. With `calm` he only takes the right pose.
    pub fn step(&mut self, scene: Scene, words: &[Rect], dock: Rect, seconds: f32, calm: bool) {
        self.time += seconds;
        self.width = dock.width();
        self.calm = calm;
        let words: Vec<Rect> = words.iter().map(|w| w.translate(-dock.min.to_vec2())).collect();
        let before = std::mem::replace(&mut self.scene, scene);
        self.find_place(&words);
        if before != scene {
            self.changed(before);
        }
        let hiding = if self.seat.is_none() && scene != Scene::Quiet {
            4.0
        } else {
            -4.0
        };
        self.sunk = (self.sunk + hiding * seconds).clamp(0.0, 1.0);
        if calm {
            self.stand_still();
            return;
        }
        if self.cheer.is_some_and(|(cheer, at)| self.time - at > cheer.lasts()) {
            self.cheer = None;
        }
        self.sparks.retain_mut(|s| {
            s.age += seconds;
            s.speed.y += 330.0 * seconds;
            s.at += s.speed * seconds;
            s.age < 1.1
        });
        let now = self.time;
        self.trail.retain(|(_, at)| now - at < 0.9);
        self.play(seconds);
    }

    /// A place with room for him, and how far he can go from there.
    fn find_place(&mut self, words: &[Rect]) {
        let clear = |x: f32, left: f32, right: f32| {
            !words.iter().any(|line| {
                x + right + 4.0 > line.left()
                    && x - left - 4.0 < line.right()
                    && line.top() < 0.0
                    && -TALL < line.bottom() - 3.0
            })
        };
        // His snowman melts when words need its place.
        if self.built.is_some_and(|(x, _)| !clear(x, 10.0, 10.0)) {
            self.built = None;
        }
        let left = if self.scene == Scene::Asking { 46.0 } else { HALF };
        let (from, until) = (left + 6.0, self.width - HALF - 6.0);
        self.seat = match self.scene {
            Scene::Quiet => None,
            Scene::Knock => Some(self.width - 6.0).filter(|x| clear(*x, HALF, 0.0)),
            _ => {
                let want = until - 34.0;
                let mut found = None;
                let mut away = 0.0;
                while found.is_none() && away < self.width {
                    found = [want - away, want + away]
                        .into_iter()
                        .find(|x| (from..=until).contains(x) && clear(*x, left, HALF));
                    away += 3.0;
                }
                found
            }
        };
        if let Some(seat) = self.seat {
            let mut free = (seat, seat);
            while free.0 - 4.0 > HALF + 6.0 && clear(free.0 - 4.0, HALF, HALF) {
                free.0 -= 4.0;
            }
            while free.1 + 4.0 < until && clear(free.1 + 4.0, HALF, HALF) {
                free.1 += 4.0;
            }
            self.free = free;
        }
    }

    fn changed(&mut self, before: Scene) {
        let outside = self.width + 40.0;
        match self.scene {
            Scene::Quiet => {
                let was_here = !matches!(before, Scene::Quiet | Scene::Knock);
                if was_here && !self.calm {
                    self.begin(Act::Leave, 9.0);
                } else {
                    self.begin(Act::Away, 0.0);
                }
                self.cheer = None;
            }
            Scene::Knock => {
                self.x = outside;
                self.built = None;
                self.begin(Act::Peek, 0.0);
            }
            Scene::Asking => {
                if matches!(self.act, Act::Away | Act::Leave) {
                    self.x = self.seat.unwrap_or(outside);
                }
                self.begin(Act::Ask, 0.0);
            }
            Scene::Idle | Scene::Working(_) => {
                if matches!(self.act, Act::Away | Act::Leave) {
                    self.x = outside;
                }
                // What he does now may fit the new situation already, and
                // several quick steps in a row should not make him nervous.
                let settled = matches!(self.act, Act::Work(_)) && self.passed() < 1.2;
                if !settled {
                    self.begin(Act::Come, 0.0);
                }
            }
        }
    }

    fn stand_still(&mut self) {
        self.cheer = None;
        self.sparks.clear();
        self.trail.clear();
        if let Some(seat) = self.seat {
            self.x = seat;
        }
        let act = match self.scene {
            Scene::Quiet => Act::Away,
            Scene::Knock => Act::Peek,
            Scene::Asking => Act::Ask,
            Scene::Working(icon) => Act::Work(icon),
            Scene::Idle => Act::Sit,
        };
        if self.act != act {
            self.begin(act, 0.0);
        }
    }

    /// Walks towards `to`. True once he is there.
    fn go(&mut self, to: f32, speed: f32, seconds: f32) -> bool {
        let left = to - self.x;
        if left.abs() < 1.5 {
            return true;
        }
        self.facing = left.signum();
        self.x += left.signum() * left.abs().min(speed * seconds);
        false
    }

    fn play(&mut self, seconds: f32) {
        let t = self.passed();
        match self.act {
            Act::Away => {}
            Act::Leave => {
                if t > 1.0 && self.go(self.width + 60.0, 170.0, seconds) {
                    self.begin(Act::Away, 0.0);
                    self.built = None;
                } else if t > 1.0 {
                    self.trail.push((self.x, self.time));
                }
            }
            Act::Peek => {
                let Some(seat) = self.seat else { return };
                // In a little, out a little: he is shy.
                let shy = if (t % 5.0) > 4.3 { 14.0 } else { 0.0 };
                self.go(seat + shy, 60.0, seconds);
                self.facing = -1.0;
            }
            Act::Ask => {
                if let Some(seat) = self.seat {
                    self.go(seat, 230.0, seconds);
                }
                self.facing = 1.0;
            }
            Act::Come => {
                let Some(seat) = self.seat else { return };
                let far = (seat - self.x).abs();
                if self.go(seat, if far > 60.0 { 150.0 } else { 80.0 }, seconds) {
                    self.next();
                }
            }
            Act::Work(icon) => self.work(icon, t, seconds),
            Act::Skate => self.skate(t),
            Act::Build => self.build(t, seconds),
            Act::Juggle | Act::Cocoa | Act::Sit | Act::Doze | Act::Catch => {
                if t > self.lasts {
                    self.next();
                }
            }
        }
    }

    /// Decides what comes next.
    fn next(&mut self) {
        let roomy = self.free.1 - self.free.0 > 110.0;
        let chance = self.dice.roll();
        match self.scene {
            Scene::Working(icon) => {
                if matches!(self.act, Act::Work(_)) && self.passed() > 6.0 {
                    // It takes a while: something to pass the time.
                    match chance {
                        c if c < 0.45 && roomy => self.begin(Act::Skate, 0.0),
                        c if c < 0.65 => self.begin(Act::Juggle, 5.0),
                        c if c < 0.85 && roomy && self.built.is_none() => self.begin(Act::Build, 0.0),
                        _ => self.begin(Act::Cocoa, 5.0),
                    }
                } else {
                    let lasts = 7.0 + chance * 4.0;
                    self.begin(Act::Work(icon), lasts);
                }
            }
            Scene::Idle => match (self.act, chance) {
                (Act::Sit, c) if c < 0.35 => self.begin(Act::Doze, 9.0),
                (Act::Sit | Act::Doze, c) if c < 0.6 && roomy => self.begin(Act::Skate, 0.0),
                (Act::Sit, c) if c < 0.8 => self.begin(Act::Catch, 4.0),
                (Act::Sit, _) => self.begin(Act::Cocoa, 6.0),
                _ => self.begin(Act::Sit, 7.0 + chance * 5.0),
            },
            _ => {}
        }
    }

    fn work(&mut self, icon: Icon, t: f32, seconds: f32) {
        let now = match self.scene {
            Scene::Working(now) => Some(now),
            _ => None,
        };
        if now != Some(icon) && t > 1.2 || t > self.lasts && self.lasts > 0.0 {
            self.next();
            return;
        }
        let Some(seat) = self.seat else { return };
        // Some work needs a bit of floor.
        let near = (seat - 34.0).max(self.free.0);
        let (from, until) = (near, (seat + 14.0).min(self.free.1));
        match icon {
            Icon::File | Icon::Look => {
                let lap = if icon == Icon::File { 3.4 } else { 6.0 };
                let to = if (t % lap) < lap / 2.0 { from } else { until };
                let speed = if icon == Icon::File { 44.0 } else { 17.0 };
                self.go(to, speed, seconds);
            }
            Icon::Hand => {
                // Pushes the big pointer along, then fetches it back.
                let to = if (t % 4.0) < 2.4 { from } else { until };
                self.go(to, 26.0, seconds);
                self.facing = -1.0;
            }
            Icon::Undo => {
                let to = if (t % 4.0) < 2.0 { from } else { until };
                self.go(to, 34.0, seconds);
                // Backwards, as if time ran the other way.
                self.facing = -self.facing;
            }
            _ => {
                self.go(seat, 60.0, seconds);
                self.facing = 1.0;
            }
        }
    }

    /// A round over the ice: away, a jump with a turn, and back.
    fn skate(&mut self, t: f32) {
        const TURN: f32 = 0.9;
        let (seat, end) = (self.seat.unwrap_or(self.x), self.free.0);
        let glide = ((seat - end) / 115.0).max(0.8);
        let ease = |p: f32| p * p * (3.0 - 2.0 * p);
        let x = if t < glide {
            self.facing = -1.0;
            egui_lerp(seat, end, ease(t / glide))
        } else if t < glide + TURN {
            let turns = ((t - glide) / TURN * 6.0).floor();
            self.facing = if turns % 2.0 == 0.0 { -1.0 } else { 1.0 };
            end
        } else if t < 2.0 * glide + TURN {
            self.facing = 1.0;
            egui_lerp(end, seat, ease((t - glide - TURN) / glide))
        } else {
            self.next();
            return;
        };
        self.x = x;
        self.trail.push((x, self.time));
    }

    fn turning(&self) -> Option<f32> {
        let seat = self.seat.unwrap_or(self.x);
        let glide = ((seat - self.free.0) / 115.0).max(0.8);
        let p = (self.passed() - glide) / 0.9;
        (0.0..1.0).contains(&p).then_some(p)
    }

    /// Fetches three snowballs from the side and stacks them.
    fn build(&mut self, t: f32, seconds: f32) {
        let site = self.free.0 + 14.0;
        let round = t % 3.6;
        let ball = (t / 3.6).floor();
        if ball >= 3.0 {
            if t > 13.2 {
                self.next();
            }
            self.facing = -1.0;
            return;
        }
        let bench = (site + 74.0).min(self.free.1);
        if round < 1.5 {
            self.go(bench, 95.0, seconds);
        } else {
            self.go(site + 32.0, 60.0, seconds);
            self.facing = -1.0;
            if round > 3.2 {
                self.built = Some((site, ball + 1.0));
            }
        }
    }

    /// Everything about this moment that can be drawn.
    fn figure(&self) -> Figure {
        let t = self.passed();
        let beat = |speed: f32| (self.time * speed).rem_euclid(2.0) < 1.0;
        let wave = |speed: f32| (self.time * speed).sin();
        let mut f = Figure {
            facing: self.facing,
            // He breathes.
            squash: if wave(2.6) > 0.3 { 0.25 } else { 0.0 },
            ..Figure::default()
        };
        let walking = |f: &mut Figure| {
            f.legs = Legs::Step(beat(9.0));
            f.lift = if beat(9.0) { 1.0 } else { 0.0 };
            f.lean = 0.5;
        };
        let seat = self.seat.unwrap_or(self.x);
        match self.act {
            Act::Away => {}
            Act::Peek => {
                f.lean = 0.5;
                f.glance = (-0.5, 0.0);
                if t % 5.0 > 1.6 && t % 5.0 < 3.0 {
                    f.arms[0] = if beat(8.0) { 3.0 } else { 2.0 };
                }
            }
            Act::Come => {
                if (seat - self.x).abs() > 60.0 {
                    f.legs = Legs::Glide;
                    f.lean = 1.0;
                    f.arms = [1.0, 0.0];
                } else {
                    walking(&mut f);
                }
            }
            Act::Leave if t < 1.0 => {
                f.eyes = Eyes::Happy;
                f.arms = [0.0, if beat(9.0) { 3.0 } else { 2.0 }];
            }
            Act::Leave | Act::Skate => {
                f.legs = Legs::Glide;
                f.lean = 1.0;
                f.arms = [1.0, 0.5];
                if let Some(p) = self.turning().filter(|_| self.act == Act::Skate) {
                    f.legs = Legs::Tuck;
                    f.lean = 0.0;
                    f.arms = [2.0, 2.0];
                    f.eyes = Eyes::Happy;
                    f.lift = 26.0 * 4.0 * p * (1.0 - p);
                }
            }
            Act::Ask => {
                f.prop = Some(Prop::Sign);
                f.arms = [2.0, 0.0];
                let again = t % 3.2;
                if again < 0.45 && !self.calm {
                    f.lift = (again / 0.45 * std::f32::consts::PI).sin() * 9.0;
                    f.legs = Legs::Tuck;
                    f.eyes = Eyes::Wide;
                } else if t > 9.0 && t % 3.2 > 1.6 {
                    // Tapping his foot.
                    f.legs = Legs::Step(beat(6.0));
                }
            }
            Act::Work(icon) => self.busy(&mut f, icon, t),
            Act::Juggle => {
                f.prop = Some(Prop::Juggle(self.time * 0.9));
                f.arms = if beat(5.4) { [1.0, 0.0] } else { [0.0, 1.0] };
                f.glance = (0.0, 0.5);
            }
            Act::Cocoa => {
                let sip = t % 2.6 > 1.5;
                f.prop = Some(Prop::Mug);
                f.arms = [0.0, if sip { 1.0 } else { 0.0 }];
                f.eyes = if sip { Eyes::Closed } else { Eyes::Open };
            }
            Act::Build => {
                if t > 10.8 {
                    f.eyes = Eyes::Happy;
                    f.arms = if beat(6.0) { [2.0, 1.0] } else { [1.0, 2.0] };
                    f.lift = (self.time * 9.0).sin().abs() * 5.0;
                } else {
                    walking(&mut f);
                    if t % 3.6 > 1.5 {
                        f.prop = Some(Prop::Snowball);
                        f.arms = [0.0, 1.0];
                    }
                }
            }
            Act::Sit => {
                f.legs = Legs::Sit(wave(4.0));
                f.glance = match (t / 1.7) as u8 % 4 {
                    0 => (-0.5, 0.0),
                    2 => (0.5, 0.0),
                    _ => (0.0, 0.0),
                };
            }
            Act::Doze => {
                f.legs = Legs::Sit(0.0);
                f.eyes = Eyes::Closed;
                f.squash = 0.5 + 0.25 * wave(1.6);
                f.prop = Some(Prop::Doze(self.time));
            }
            Act::Catch => {
                f.glance = (wave(1.3) * 0.5, 0.75);
                f.arms = if t % 2.0 > 1.4 { [3.0, 3.0] } else { [1.0, 1.0] };
                f.lift = if t % 2.0 > 1.4 {
                    (((t % 2.0) - 1.4) / 0.6 * std::f32::consts::PI).sin() * 11.0
                } else {
                    0.0
                };
            }
        }
        self.react(&mut f);
        if self.time % 3.7 < 0.13 && f.eyes == Eyes::Open && !self.calm {
            f.eyes = Eyes::Closed;
        }
        f
    }

    fn busy(&self, f: &mut Figure, icon: Icon, t: f32) {
        let beat = |speed: f32| (self.time * speed).rem_euclid(2.0) < 1.0;
        let seat = self.seat.unwrap_or(self.x);
        let step = |f: &mut Figure| {
            f.legs = Legs::Step(beat(8.0));
            f.lift = if beat(8.0) { 1.0 } else { 0.0 };
        };
        match icon {
            Icon::Command => {
                f.prop = Some(Prop::Laptop);
                // Types in bursts, and thinks in between.
                if t % 4.2 < 3.2 || self.calm {
                    f.arms = if beat(11.0) { [-1.0, 0.0] } else { [0.0, -1.0] };
                } else {
                    f.glance = (0.5, 0.5);
                    f.arms = [0.0, 1.0];
                }
            }
            Icon::Look | Icon::Screen => {
                f.prop = Some(Prop::Glass);
                f.arms = [0.0, 1.0];
                f.lean = 0.5;
                if icon == Icon::Look {
                    f.legs = Legs::Step(beat(4.0));
                } else {
                    f.glance = ((self.time * 1.4).sin() * 0.5, 0.0);
                }
            }
            Icon::File => {
                step(f);
                if self.facing < 0.0 {
                    f.prop = Some(Prop::Papers);
                    f.arms = [1.0, 0.0];
                    f.lean = -0.5;
                }
            }
            Icon::Download => {
                let fall = (t % 1.8) / 1.0;
                f.prop = Some(Prop::Parcel(fall.min(1.0).powi(2)));
                f.arms = [3.0, 3.0];
                f.glance = (0.0, 0.5);
                if (1.0..1.25).contains(&fall) {
                    f.squash = 1.0;
                    f.eyes = Eyes::Closed;
                }
            }
            Icon::Hand => {
                step(f);
                f.prop = Some(Prop::Arrow);
                f.lean = 1.0;
                f.arms = [1.0, 0.0];
            }
            Icon::Message => {
                f.prop = Some(Prop::Bubble((t * 2.2) as u8 % 4));
                f.arms = [0.0, if beat(3.0) { 1.0 } else { 0.0 }];
            }
            Icon::Undo => {
                step(f);
                f.lean = -0.5;
            }
            Icon::Open => {
                // Knock, knock.
                f.arms = [0.0, if t % 1.4 < 0.7 && beat(9.0) { 2.0 } else { 1.0 }];
                f.lean = 0.5;
            }
        }
        if (seat - self.x).abs() > 3.0 && matches!(icon, Icon::Command | Icon::Download | Icon::Message | Icon::Open) {
            step(f);
        }
    }

    fn react(&self, f: &mut Figure) {
        let Some((cheer, at)) = self.cheer else { return };
        let p = ((self.time - at) / cheer.lasts()).clamp(0.0, 1.0);
        let hops = |many: f32, tall: f32| (p * many * std::f32::consts::PI).sin().abs() * tall;
        match cheer {
            Cheer::Yes => {
                f.eyes = Eyes::Happy;
                f.arms = [3.0, 3.0];
                f.lift = hops(3.0, 18.0);
                f.legs = Legs::Tuck;
                f.prop = None;
            }
            Cheer::No => {
                // Fine! He shakes it off.
                f.prop = None;
                f.squash = if p < 0.6 { 0.75 } else { 0.0 };
                f.glance = (((p * 22.0).sin() * 0.75).clamp(-0.5, 0.5), 0.0);
                f.eyes = if p < 0.25 { Eyes::Closed } else { Eyes::Open };
            }
            Cheer::Step => f.lift = hops(1.0, 8.0),
            Cheer::Poke(turn) => match turn % 3 {
                0 => {
                    f.eyes = Eyes::Happy;
                    f.arms = [0.0, if ((p * 12.0) as u8).is_multiple_of(2) { 3.0 } else { 2.0 }];
                    f.prop = Some(Prop::Heart(p));
                }
                1 => {
                    f.facing = if ((p * 7.0) as u8).is_multiple_of(2) { 1.0 } else { -1.0 };
                    f.arms = [2.0, 2.0];
                    f.legs = Legs::Tuck;
                    f.lift = hops(1.0, 30.0);
                    f.prop = None;
                }
                _ => {
                    f.eyes = Eyes::Wide;
                    f.squash = if p < 0.2 { 1.5 } else { -0.5 * (1.0 - p) };
                    f.lift = if p < 0.2 { 0.0 } else { hops(2.0, 14.0) };
                }
            },
        }
    }

    /// A click on him.
    pub fn touch(&mut self, ui: &Ui, dock: Rect) {
        if self.act == Act::Away || self.sunk > 0.1 {
            return;
        }
        let feet = pos2(self.x, 0.0) + dock.min.to_vec2();
        let body = Rect::from_min_max(feet - vec2(22.0, 48.0), feet + vec2(22.0, -3.0));
        // Pressing only, so the keyboard and screen readers skip over him.
        let him = ui.interact(body, Id::unique("buddy"), Sense::DRAG);
        if him.hovered() {
            ui.set_cursor_icon(CursorIcon::PointingHand);
        }
        if him.drag_started() {
            self.cheer(Cheer::Poke(self.pokes));
            self.pokes = self.pokes.wrapping_add(1);
            if self.pokes % 3 == 1 {
                self.burst(6);
            }
        }
    }

    pub fn paint(&self, painter: &Painter, dock: Rect) {
        let origin = dock.min.to_vec2();
        if let Some((x, balls)) = self.built {
            buddy::paint(painter, pos2(x, 0.0) + origin, &buddy::snowman(balls as u8));
        }
        if self.act == Act::Away {
            return;
        }
        for (x, at) in &self.trail {
            let fade = 1.0 - (self.time - at) / 0.9;
            let mark = Rect::from_min_size(pos2(x - 5.0, 1.0) + origin, vec2(10.0, 1.0));
            painter.rect_filled(mark, 0.0, IVORY.gamma_multiply(fade * 0.35));
        }
        let feet = pos2(self.x, self.sunk * (TALL + 14.0)) + origin;
        let blocks = buddy::blocks(&self.figure());
        if self.sunk > 0.0 {
            let clip = painter.clip_rect();
            let above = Rect::from_min_max(clip.min, pos2(clip.right(), dock.top()));
            buddy::paint(&painter.with_clip_rect(above), feet, &blocks);
        } else {
            buddy::paint(painter, feet, &blocks);
        }
        for spark in &self.sparks {
            let size = Vec2::splat(3.0);
            let colour = spark.colour.gamma_multiply((1.2 - spark.age).clamp(0.0, 1.0));
            painter.rect_filled(Rect::from_center_size(spark.at + origin, size), 0.0, colour);
        }
    }

    #[cfg(test)]
    pub fn is_skating(&self) -> bool {
        self.act == Act::Skate
    }

    /// Where he is, to check that he covers nothing.
    #[cfg(test)]
    pub fn standing(&self, dock: Rect) -> Option<Rect> {
        let here = self.act != Act::Away && self.sunk < 1.0;
        here.then(|| {
            let feet = pos2(self.x, 0.0) + dock.min.to_vec2();
            Rect::from_min_max(feet - vec2(HALF, TALL), feet + vec2(HALF, 0.0))
        })
    }
}

fn egui_lerp(from: f32, to: f32, part: f32) -> f32 {
    from + (to - from) * part
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dock() -> Rect {
        Rect::from_min_size(pos2(8.0, 300.0), vec2(424.0, 300.0))
    }

    /// Plays scenes for a long time and looks where he goes.
    #[test]
    fn he_never_stands_in_front_of_words() {
        let words = [
            Rect::from_min_max(pos2(36.0, 262.0), pos2(250.0, 282.0)),
            Rect::from_min_max(pos2(36.0, 230.0), pos2(396.0, 246.0)),
        ];
        let mut stage = Stage::new();
        let scenes = [
            Scene::Working(Icon::Command),
            Scene::Idle,
            Scene::Working(Icon::File),
            Scene::Asking,
            Scene::Working(Icon::Hand),
            Scene::Working(Icon::Look),
        ];
        // He built it when there was room; then the words came.
        stage.built = Some((60.0, 3.0));
        for scene in scenes {
            for frame in 0..2_400 {
                stage.step(scene, &words, dock(), 1.0 / 30.0, false);
                // He needs a moment to get out of the way.
                if frame > 60
                    && let Some(place) = stage.standing(dock())
                {
                    if let Some((x, _)) = stage.built {
                        let snowman = Rect::from_min_max(pos2(x + 8.0 - 9.0, 270.0), pos2(x + 8.0 + 9.0, 300.0));
                        for line in &words {
                            assert!(!snowman.intersect(*line).is_positive(), "the snowman covers {line:?}");
                        }
                    }
                    for line in &words {
                        let shared = place.shrink(4.0).intersect(*line);
                        assert!(
                            !shared.is_positive(),
                            "{scene:?} {:?}: {place:?} covers {line:?}",
                            stage.act
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn he_is_only_there_while_someone_is_connected() {
        let mut stage = Stage::new();
        let run = |stage: &mut Stage, scene, seconds: u16| {
            for _ in 0..seconds * 30 {
                stage.step(scene, &[], dock(), 1.0 / 30.0, false);
            }
        };
        run(&mut stage, Scene::Quiet, 3);
        assert!(stage.standing(dock()).is_none());
        run(&mut stage, Scene::Working(Icon::Command), 4);
        assert!(stage.standing(dock()).is_some());
        run(&mut stage, Scene::Quiet, 8);
        assert!(stage.standing(dock()).is_none(), "he leaves with Claude");
    }

    /// Every act at several moments, as one picture for people to look at.
    #[test]
    fn draw_every_pose() {
        const COLUMNS: usize = 10;
        const CELL: (usize, usize) = (150, 130);
        const SCALE: f32 = 1.5;
        let acts = [
            (Act::Come, Scene::Idle, 0.4),
            (Act::Peek, Scene::Knock, 0.5),
            (Act::Ask, Scene::Asking, 0.1),
            (Act::Work(Icon::Command), Scene::Working(Icon::Command), 0.45),
            (Act::Work(Icon::Look), Scene::Working(Icon::Look), 0.4),
            (Act::Work(Icon::File), Scene::Working(Icon::File), 0.35),
            (Act::Work(Icon::Download), Scene::Working(Icon::Download), 0.18),
            (Act::Work(Icon::Hand), Scene::Working(Icon::Hand), 0.4),
            (Act::Work(Icon::Message), Scene::Working(Icon::Message), 0.3),
            (Act::Skate, Scene::Working(Icon::Command), 0.5),
            (Act::Juggle, Scene::Working(Icon::Command), 0.17),
            (Act::Cocoa, Scene::Idle, 0.3),
            (Act::Build, Scene::Working(Icon::Command), 1.4),
            (Act::Sit, Scene::Idle, 0.5),
            (Act::Doze, Scene::Idle, 0.4),
            (Act::Catch, Scene::Idle, 0.25),
            (Act::Leave, Scene::Quiet, 0.35),
        ];
        let (width, height) = (COLUMNS * CELL.0, (acts.len() + 3) * CELL.1);
        let mut sheet = vec![crate::look::NIGHT; width * height];
        let mut show = |stage: &Stage, column: usize, row: usize| {
            let blocks = buddy::blocks(&stage.figure());
            let picture = buddy::picture(&blocks, SCALE, CELL, vec2(50.0, 80.0));
            for (index, colour) in picture.into_iter().enumerate() {
                if colour.a() > 0 {
                    let (x, y) = (index % CELL.0 + column * CELL.0, index / CELL.0 + row * CELL.1);
                    sheet[y * width + x] = colour;
                }
            }
        };
        for (row, (act, scene, step)) in acts.into_iter().enumerate() {
            let mut stage = Stage::new();
            stage.step(scene, &[], dock(), 0.01, false);
            stage.x = 330.0;
            stage.begin(act, 99.0);
            for column in 0..COLUMNS {
                show(&stage, column, row);
                stage.time += step;
                stage.play(step);
                stage.act = act;
            }
        }
        for (row, cheer) in [Cheer::Yes, Cheer::No, Cheer::Poke(1)].into_iter().enumerate() {
            let mut stage = Stage::new();
            stage.step(Scene::Idle, &[], dock(), 0.01, false);
            stage.begin(Act::Sit, 99.0);
            stage.cheer(cheer);
            for column in 0..COLUMNS {
                show(&stage, column, row + acts.len());
                stage.time += cheer.lasts() / 10.0;
            }
        }
        let bytes: Vec<u8> = sheet.iter().flat_map(Color32::to_array).collect();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
        std::fs::create_dir_all(&folder).unwrap();
        let size = |v: usize| u32::try_from(v).unwrap();
        image::save_buffer(
            folder.join("buddy.png"),
            &bytes,
            size(width),
            size(height),
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}
