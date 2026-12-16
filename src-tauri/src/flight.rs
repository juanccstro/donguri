//! How she gets home after being let go in the air: thrown, she keeps the
//! push for a moment and glides back; dropped, she comes down on an acorn
//! parachute. Only the physics: `presence` owns the window and the thread.
//!
//! Positions are the top-left corner of the squirrel, in physical pixels.

use serde::Serialize;
use std::{
    collections::VecDeque,
    f64::consts::TAU,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Glide,
    Chute,
}

/// Pointer speed (at 100% scale, px/s) from which letting go is a throw.
const THROW: f64 = 800.0;
/// Hardest throw that counts.
const MAX_THROW: f64 = 3000.0;
/// The parachute opens after this short fall (the page draws it opening).
const OPEN: f64 = 0.25;
/// One swing of the parachute, there and back; the page uses the same.
const SWING: f64 = 2.0;

pub fn is_throw(velocity: (f64, f64), scale: f64) -> bool {
    velocity.0.hypot(velocity.1) > THROW * scale
}

/// The last moments of the pointer, to know how fast it was when let go.
#[derive(Clone, Default)]
pub struct Trail(VecDeque<(Instant, f64, f64)>);

impl Trail {
    const WINDOW: Duration = Duration::from_millis(90);

    pub fn push(&mut self, now: Instant, x: f64, y: f64) {
        self.0.push_back((now, x, y));
        while self.0.front().is_some_and(|(t, ..)| now.duration_since(*t) > Self::WINDOW) {
            self.0.pop_front();
        }
    }

    /// Pixels per second over the last moments; held still, zero.
    pub fn velocity(&self) -> (f64, f64) {
        let (Some(a), Some(b)) = (self.0.front(), self.0.back()) else { return (0.0, 0.0) };
        let dt = b.0.duration_since(a.0).as_secs_f64();
        if dt < 0.008 {
            return (0.0, 0.0);
        }
        ((b.1 - a.1) / dt, (b.2 - a.2) / dt)
    }
}

pub struct Flight {
    pub kind: Kind,
    pos: (f64, f64),
    vel: (f64, f64),
    home: (f64, f64),
    /// Side of the squirrel in pixels.
    size: f64,
    /// Display scale: the same flight on a 4K screen covers more pixels.
    scale: f64,
    time: f64,
    /// When she should be home (parachute) or is sent straight there (both).
    total: f64,
    right: bool,
    tilt: i32,
}

impl Flight {
    pub fn new(kind: Kind, pos: (f64, f64), vel: (f64, f64), home: (f64, f64), size: f64, scale: f64) -> Self {
        let distance = (home.0 - pos.0).hypot(home.1 - pos.1);
        let speed = vel.0.hypot(vel.1);
        let cap = if speed > MAX_THROW * scale { MAX_THROW * scale / speed } else { 1.0 };
        let total = match kind {
            Kind::Glide => 6.0,
            Kind::Chute => (0.8 + distance / (300.0 * scale)).clamp(1.4, 6.0),
        };
        let toward = if kind == Kind::Glide { vel.0 } else { home.0 - pos.0 };
        Self {
            kind,
            pos,
            vel: (vel.0 * cap, vel.1 * cap),
            home,
            size,
            scale,
            time: 0.0,
            total,
            right: toward > 0.0,
            tilt: 0,
        }
    }

    /// Advances `dt` seconds; true once she is home. `on_screen` tells whether
    /// a point belongs to any monitor: she slides along the ones that end.
    pub fn step(&mut self, dt: f64, on_screen: impl Fn(f64, f64) -> bool) -> bool {
        self.time += dt;
        let left = (self.home.0 - self.pos.0, self.home.1 - self.pos.1);
        let distance = left.0.hypot(left.1);
        let s = self.scale;
        // Speed she would like to have, and how eagerly she gets there.
        let (wish, gain) = match self.kind {
            Kind::Glide => {
                // First the throw wins; then the glide takes over.
                let grip = ((self.time - 0.12) / 0.7).clamp(0.0, 1.0);
                let speed = (distance * 2.6 + 90.0 * s).min(1000.0 * s);
                (toward(left, distance, speed), 1.2 + 5.3 * grip * grip)
            }
            Kind::Chute if self.time < OPEN => ((self.vel.0, 900.0 * s), 3.0),
            Kind::Chute => {
                let speed = distance / (self.total - self.time).max(0.3);
                (toward(left, distance, speed.clamp(110.0 * s, 1500.0 * s)), 5.0)
            }
        };
        let k = 1.0 - (-gain * dt).exp();
        self.vel.0 += (wish.0 - self.vel.0) * k;
        self.vel.1 += (wish.1 - self.vel.1) * k;

        // Out of time (should not happen): nothing gets in her way any more.
        let free = self.time > self.total + 2.0;
        if free {
            self.vel = toward(left, distance, 1500.0 * s);
        }
        let half = self.size / 2.0;
        let x = self.pos.0 + self.vel.0 * dt;
        let front = if self.vel.0 > 0.0 { x + self.size } else { x };
        if free || on_screen(front, self.pos.1 + half) {
            self.pos.0 = x;
        } else {
            self.vel.0 *= -0.25;
        }
        let y = self.pos.1 + self.vel.1 * dt;
        let front = if self.vel.1 > 0.0 { y + self.size } else { y };
        if free || on_screen(self.pos.0 + half, front) {
            self.pos.1 = y;
        } else {
            self.vel.1 *= -0.25;
        }

        if self.kind == Kind::Glide {
            if self.vel.0.abs() > 70.0 * s {
                self.right = self.vel.0 > 0.0;
            }
            let angle = self.vel.1.atan2(self.vel.0.abs().max(120.0 * s)).to_degrees();
            self.tilt = (angle.clamp(-40.0, 40.0) / 8.0).round() as i32 * 8;
        }
        let reach = self.vel.0.hypot(self.vel.1) * dt + 2.0;
        (self.home.0 - self.pos.0).hypot(self.home.1 - self.pos.1) <= reach || self.time > self.total + 6.0
    }

    /// Where to draw her: on the parachute she also drifts side to side.
    pub fn drawn(&self) -> (f64, f64) {
        if self.kind == Kind::Glide || self.time < OPEN {
            return self.pos;
        }
        let distance = (self.home.0 - self.pos.0).hypot(self.home.1 - self.pos.1);
        let calm = ((self.time - OPEN) / 0.6).min(1.0) * (distance / (self.size * 1.5)).min(1.0);
        let swing = ((self.time - OPEN) * TAU / SWING).sin() * self.size * 0.28 * calm;
        (self.pos.0 + swing, self.pos.1)
    }

    /// Looking right, and nose angle in degrees (positive: down).
    pub fn attitude(&self) -> (bool, i32) {
        (self.right, self.tilt)
    }
}

fn toward(left: (f64, f64), distance: f64, speed: f64) -> (f64, f64) {
    if distance < 0.5 {
        return (0.0, 0.0);
    }
    (left.0 / distance * speed, left.1 / distance * speed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    /// A 1920×1080 screen with a taller one on its right.
    fn on_screen(x: f64, y: f64) -> bool {
        (0.0..=1920.0).contains(&x) && (0.0..=1080.0).contains(&y)
            || (1920.0..=3000.0).contains(&x) && (-290.0..=1630.0).contains(&y)
    }

    /// Flies until home; returns seconds and the farthest she got.
    fn fly(mut f: Flight) -> (f64, (f64, f64), (f64, f64)) {
        let (mut min, mut max) = (f.pos, f.pos);
        for i in 1..2000 {
            let home = f.step(DT, on_screen);
            min = (min.0.min(f.pos.0), min.1.min(f.pos.1));
            max = (max.0.max(f.pos.0), max.1.max(f.pos.1));
            if home {
                let gap = (f.home.0 - f.pos.0).hypot(f.home.1 - f.pos.1);
                assert!(gap < 40.0, "landed {gap} px away");
                return (i as f64 * DT, min, max);
            }
        }
        panic!("never landed");
    }

    #[test]
    fn a_throw_goes_its_way_first_and_comes_back() {
        // From the bottom right, thrown up and to the left.
        let (secs, min, _) =
            fly(Flight::new(Kind::Glide, (1500.0, 700.0), (-2000.0, -1500.0), (1600.0, 1016.0), 64.0, 1.0));
        assert!(min.0 < 1200.0, "she should travel with the throw: {min:?}");
        assert!(min.1 >= 0.0);
        assert!((1.0..5.0).contains(&secs), "{secs} s");
    }

    #[test]
    fn she_never_leaves_the_screens() {
        for angle in 0..36 {
            let a = angle as f64 * 10f64.to_radians();
            let v = (a.cos() * 9000.0, a.sin() * 9000.0);
            let (secs, min, max) = fly(Flight::new(Kind::Glide, (900.0, 300.0), v, (0.0, 500.0), 64.0, 1.0));
            assert!(secs < 7.0, "{angle}: {secs} s");
            assert!(min.0 >= 0.0 && min.1 >= -290.0 && max.0 <= 2936.0 && max.1 <= 1566.0, "{angle}");
        }
    }

    #[test]
    fn the_parachute_reaches_every_edge() {
        for home in [(1600.0, 1016.0), (20.0, 0.0), (0.0, 500.0), (1856.0, 900.0)] {
            let (secs, ..) = fly(Flight::new(Kind::Chute, (900.0, 400.0), (200.0, 100.0), home, 64.0, 1.0));
            assert!((1.2..6.8).contains(&secs), "{home:?}: {secs} s");
        }
    }

    #[test]
    fn she_gets_home_from_the_other_screen() {
        // Below the end of the first screen: she must go around the corner.
        for kind in [Kind::Glide, Kind::Chute] {
            let (secs, ..) = fly(Flight::new(kind, (2400.0, 1500.0), (0.0, 0.0), (300.0, 1016.0), 64.0, 1.0));
            assert!(secs < 9.0, "{kind:?}: {secs} s");
        }
    }

    #[test]
    fn holding_still_before_letting_go_is_not_a_throw() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut t = Trail::default();
        for i in 0..10 {
            t.push(at(i * 10), i as f64 * 30.0, 0.0);
        }
        assert!(is_throw(t.velocity(), 1.0));
        t.push(at(400), 270.0, 0.0);
        assert!(!is_throw(t.velocity(), 1.0));
    }
}
