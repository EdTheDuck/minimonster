//! Behavior state machine and physics. Pure logic: no OS calls, so it ports as is.

use crate::sprite::Sheet;

/// Every animation tag the pet plays. The sprite test checks the sheet has them all.
#[cfg(test)]
pub const TAGS: &[&str] = &["walk", "idle", "look", "sit_down", "sit", "yawn", "sleep", "dragged", "fall", "land"];

const WALK_SPEED: f32 = 48.0; // art px per second
const GRAVITY: f32 = 1400.0; // art px per second^2
const MAX_FALL: f32 = 900.0; // art px per second
const SLEEPY_AFTER_SECS: u32 = 5 * 60;

pub const MAX_LEVEL: u32 = 100;

/// XP needed to reach `level` from level 1: 100k x (level - 1)^2.5. Tuned on real use:
/// level 2 after a handful of Claude Code turns, level 100 after about a year of heavy use.
pub fn xp_for_level(level: u32) -> i64 {
    (100_000.0 * f64::from(level.saturating_sub(1)).powf(2.5)).round() as i64
}

pub fn level_for_xp(xp: i64) -> u32 {
    (2..=MAX_LEVEL).take_while(|&l| xp >= xp_for_level(l)).last().unwrap_or(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Snapshot of the desktop, built by the platform layer every tick.
pub struct World {
    pub monitor: Rect,
    pub ground_y: i32,
    pub scale: f32,
    pub user_idle_secs: u32,
    /// Window top edges visible at the pet's x. Filled only when `needs_platforms()`.
    pub platforms: Vec<Platform>,
}

/// A window's top edge from `x0` to `x1`, physical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub id: u64,
    pub y: i32,
    pub x0: i32,
    pub x1: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Walk,
    Stand,
    Look,
    SitDown,
    Sit,
    SitUp,
    Yawn,
    Sleep,
    Dragged,
    Fall,
    Land,
}

pub struct Pet {
    /// Center x of the feet, physical px.
    pub x: f32,
    /// Feet y: the pet's lowest pixel row sits just above this line.
    pub y: f32,
    pub facing_right: bool,
    pub state: State,
    /// Window the pet stands on; None means the ground.
    on: Option<u64>,
    vy: f32,
    timer: f32,
    /// Sleeping because the user went away: wake on input, not on a timer.
    sleep_until_input: bool,
    /// Sitting down on the way to a nap.
    sleepy: bool,
    grab: (f32, f32),
    anim: Anim,
    rng: u64,
}

struct Anim {
    from: usize,
    to: usize,
    frame: usize,
    elapsed_ms: f32,
    looping: bool,
    reverse: bool,
    done: bool,
}

impl Pet {
    /// Spawns at `x`, `y` (feet), falling.
    pub fn new(x: f32, y: f32, seed: u64, sheet: &Sheet) -> Pet {
        let mut pet = Pet {
            x,
            y,
            facing_right: true,
            state: State::Fall,
            on: None,
            vy: 0.0,
            timer: 0.0,
            sleep_until_input: false,
            sleepy: false,
            grab: (0.0, 0.0),
            anim: Anim { from: 0, to: 0, frame: 0, elapsed_ms: 0.0, looping: true, reverse: false, done: false },
            rng: seed | 1,
        };
        pet.enter(State::Fall, sheet);
        pet
    }

    pub fn frame(&self) -> usize {
        self.anim.frame
    }

    /// Window edges matter only while falling or standing on a window.
    pub fn needs_platforms(&self) -> bool {
        self.state == State::Fall || self.on.is_some()
    }

    pub fn grab(&mut self, cursor: (i32, i32), sheet: &Sheet) {
        self.grab = (cursor.0 as f32 - self.x, cursor.1 as f32 - self.y);
        self.on = None;
        self.enter(State::Dragged, sheet);
    }

    pub fn drag_to(&mut self, cursor: (i32, i32)) {
        if self.state == State::Dragged {
            self.x = cursor.0 as f32 - self.grab.0;
            self.y = cursor.1 as f32 - self.grab.1;
        }
    }

    pub fn release(&mut self, sheet: &Sheet) {
        if self.state == State::Dragged {
            self.enter(State::Fall, sheet);
        }
    }

    /// Drop from the top of `monitor`, used for "bring pet home".
    pub fn respawn(&mut self, monitor: Rect, sheet: &Sheet) {
        self.x = (monitor.left + monitor.right) as f32 / 2.0;
        self.y = monitor.top as f32 + 1.0;
        self.on = None;
        self.enter(State::Fall, sheet);
    }

    pub fn update(&mut self, w: &World, dt: f32, sheet: &Sheet) {
        self.animate(dt, sheet);
        if self.state == State::Dragged {
            return;
        }

        let half = sheet.w as f32 * w.scale / 2.0;
        let (left, right) = (w.monitor.left as f32 + half, w.monitor.right as f32 - half);
        self.x = self.x.clamp(left, right.max(left));
        let ground = w.ground_y as f32;

        if self.state != State::Fall {
            if let Some(id) = self.on {
                // Window closed, minimized, covered, moved, or walked off its end.
                let still = w.platforms.iter().any(|p| {
                    p.id == id && (p.y as f32 - self.y).abs() < 0.5 && (p.x0 as f32..p.x1 as f32).contains(&self.x)
                });
                if !still {
                    self.on = None;
                    self.enter(State::Fall, sheet);
                }
            } else if self.y < ground - 0.5 {
                // Ground moved (taskbar resized, monitor change).
                self.enter(State::Fall, sheet);
            } else {
                self.y = ground;
            }
        }

        // User walked away: get sleepy unless already napping or airborne.
        if w.user_idle_secs >= SLEEPY_AFTER_SECS
            && matches!(self.state, State::Walk | State::Stand | State::Look)
        {
            self.sleepy = true;
            self.enter(State::SitDown, sheet);
        }

        self.timer -= dt;
        match self.state {
            State::Walk => {
                let dir = if self.facing_right { 1.0 } else { -1.0 };
                self.x += dir * WALK_SPEED * w.scale * dt;
                if self.x >= right {
                    self.x = right;
                    self.facing_right = false;
                } else if self.x <= left {
                    self.x = left;
                    self.facing_right = true;
                }
                if self.timer <= 0.0 {
                    let next = self.pick(&[(State::Stand, 5), (State::Look, 3), (State::SitDown, 2)]);
                    self.enter(next, sheet);
                }
            }
            State::Stand => {
                if self.timer <= 0.0 {
                    let next = self.pick(&[(State::Walk, 6), (State::Look, 2), (State::SitDown, 2)]);
                    self.enter(next, sheet);
                }
            }
            State::Look | State::Land | State::SitUp => {
                if self.anim.done {
                    if self.state == State::Look && self.roll(50) {
                        self.facing_right = !self.facing_right; // saw something behind it
                    }
                    self.enter(State::Stand, sheet);
                }
            }
            State::SitDown => {
                if self.anim.done {
                    let next = if self.sleepy { State::Yawn } else { State::Sit };
                    self.enter(next, sheet);
                }
            }
            State::Sit => {
                if self.timer <= 0.0 {
                    let next = if self.roll(25) { State::Yawn } else { State::SitUp };
                    self.enter(next, sheet);
                }
            }
            State::Yawn => {
                if self.anim.done {
                    self.sleep_until_input = w.user_idle_secs >= SLEEPY_AFTER_SECS;
                    self.sleepy = false;
                    self.enter(State::Sleep, sheet);
                }
            }
            State::Sleep => {
                let wake = if self.sleep_until_input { w.user_idle_secs < 2 } else { self.timer <= 0.0 };
                if wake {
                    self.enter(State::SitUp, sheet);
                }
            }
            State::Fall => {
                self.vy = (self.vy + GRAVITY * w.scale * dt).min(MAX_FALL * w.scale);
                let next = self.y + self.vy * dt;
                // Highest edge crossed this tick wins; the ground catches everything.
                let mut land = (next >= ground).then_some((ground, None));
                for p in &w.platforms {
                    let py = p.y as f32;
                    let crossed = self.y <= py && py <= next && (p.x0 as f32..p.x1 as f32).contains(&self.x);
                    if crossed && land.is_none_or(|(y, _)| py < y) {
                        land = Some((py, Some(p.id)));
                    }
                }
                match land {
                    Some((y, on)) => {
                        self.y = y;
                        self.on = on;
                        self.enter(State::Land, sheet);
                    }
                    None => self.y = next,
                }
            }
            State::Dragged => {}
        }
    }

    fn enter(&mut self, state: State, sheet: &Sheet) {
        self.state = state;
        let (tag, looping, reverse, secs) = match state {
            State::Walk => ("walk", true, false, self.range(3.0, 12.0)),
            State::Stand => ("idle", true, false, self.range(1.5, 5.0)),
            State::Look => ("look", false, false, 0.0),
            State::SitDown => ("sit_down", false, false, 0.0),
            State::Sit => ("sit", true, false, self.range(8.0, 45.0)),
            State::SitUp => ("sit_down", false, true, 0.0),
            State::Yawn => ("yawn", false, false, 0.0),
            State::Sleep => ("sleep", true, false, self.range(20.0, 60.0)),
            State::Dragged => ("dragged", true, false, 0.0),
            State::Fall => ("fall", true, false, 0.0),
            State::Land => ("land", false, false, 0.0),
        };
        if state == State::Walk && self.roll(40) {
            self.facing_right = !self.facing_right;
        }
        if state == State::Fall {
            self.vy = 0.0;
        }
        self.timer = secs;
        let (from, to) = sheet.tag(tag);
        self.anim = Anim {
            from,
            to,
            frame: if reverse { to } else { from },
            elapsed_ms: 0.0,
            looping,
            reverse,
            done: false,
        };
    }

    fn animate(&mut self, dt: f32, sheet: &Sheet) {
        let a = &mut self.anim;
        if a.done {
            return;
        }
        a.elapsed_ms += dt * 1000.0;
        while a.elapsed_ms >= sheet.duration_ms(a.frame) as f32 {
            a.elapsed_ms -= sheet.duration_ms(a.frame) as f32;
            let last = if a.reverse { a.frame == a.from } else { a.frame == a.to };
            if last {
                if !a.looping {
                    a.done = true;
                    return;
                }
                a.frame = if a.reverse { a.to } else { a.from };
            } else if a.reverse {
                a.frame -= 1;
            } else {
                a.frame += 1;
            }
        }
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64: plenty for picking idle animations
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    fn roll(&mut self, percent: u64) -> bool {
        self.next_rand() % 100 < percent
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next_rand() % 10_000) as f32 / 10_000.0 * (hi - lo)
    }

    fn pick(&mut self, weighted: &[(State, u64)]) -> State {
        let total: u64 = weighted.iter().map(|w| w.1).sum();
        let mut r = self.next_rand() % total;
        for &(s, weight) in weighted {
            if r < weight {
                return s;
            }
            r -= weight;
        }
        weighted[0].0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> Sheet {
        Sheet::load(include_bytes!("../assets/imp.png"), include_str!("../assets/imp.json")).unwrap()
    }

    fn world(idle: u32) -> World {
        World {
            monitor: Rect { left: 0, top: 0, right: 1920, bottom: 1080 },
            ground_y: 1032,
            scale: 2.0,
            user_idle_secs: idle,
            platforms: Vec::new(),
        }
    }

    fn run(pet: &mut Pet, w: &World, secs: f32, s: &Sheet) {
        for _ in 0..(secs * 30.0) as usize {
            pet.update(w, 1.0 / 30.0, s);
        }
    }

    #[test]
    fn levels_start_at_one_and_cap_at_max() {
        assert_eq!(level_for_xp(0), 1);
        assert_eq!(level_for_xp(99_999), 1);
        assert_eq!(level_for_xp(100_000), 2);
        assert_eq!(level_for_xp(xp_for_level(10) - 1), 9);
        assert_eq!(level_for_xp(xp_for_level(10)), 10);
        assert_eq!(level_for_xp(i64::MAX), MAX_LEVEL);
        assert!((2..=MAX_LEVEL).all(|l| xp_for_level(l) > xp_for_level(l - 1)));
    }

    #[test]
    fn lands_on_window_and_falls_when_it_goes() {
        let s = sheet();
        let mut pet = Pet::new(500.0, 100.0, 9, &s);
        let mut w = world(0);
        w.platforms = vec![Platform { id: 7, y: 600, x0: 300, x1: 900 }];
        run(&mut pet, &w, 3.0, &s);
        assert_eq!(pet.y, 600.0, "must land on the window, not the taskbar");
        assert!(pet.needs_platforms());
        w.platforms.clear(); // window closed
        run(&mut pet, &w, 3.0, &s);
        assert_eq!(pet.y, 1032.0);
        assert!(!pet.needs_platforms());
    }

    #[test]
    fn walks_off_window_edge() {
        let s = sheet();
        let mut w = world(0);
        w.platforms = vec![Platform { id: 7, y: 600, x0: 300, x1: 900 }];
        // A narrow window: any walk takes the pet off one end within a minute.
        w.platforms[0].x1 = 520;
        let mut pet = Pet::new(500.0, 100.0, 11, &s);
        run(&mut pet, &w, 60.0, &s);
        assert_eq!(pet.y, 1032.0);
    }

    #[test]
    fn falls_lands_and_stays_on_screen() {
        let s = sheet();
        let mut pet = Pet::new(5000.0, 0.0, 42, &s);
        let w = world(0);
        for _ in 0..30 * 600 {
            pet.update(&w, 1.0 / 30.0, &s);
            assert!(pet.x >= 32.0 && pet.x <= 1920.0 - 32.0, "x out of monitor: {}", pet.x);
            assert!(pet.y <= 1032.0);
        }
        assert_eq!(pet.y, 1032.0);
        assert_ne!(pet.state, State::Fall);
    }

    #[test]
    fn sleeps_when_user_is_away_and_wakes_on_input() {
        let s = sheet();
        let mut pet = Pet::new(500.0, 1032.0, 7, &s);
        for _ in 0..30 * 10 {
            pet.update(&world(600), 1.0 / 30.0, &s);
        }
        assert_eq!(pet.state, State::Sleep);
        for _ in 0..30 * 10 {
            pet.update(&world(600), 1.0 / 30.0, &s);
        }
        assert_eq!(pet.state, State::Sleep, "must not wake on a timer while the user is away");
        pet.update(&world(0), 1.0 / 30.0, &s);
        assert_eq!(pet.state, State::SitUp);
    }

    #[test]
    fn drag_and_drop_falls_back_to_ground() {
        let s = sheet();
        let mut pet = Pet::new(500.0, 1032.0, 3, &s);
        pet.grab((510, 1000), &s);
        pet.drag_to((910, 400));
        assert_eq!((pet.x, pet.y), (900.0, 432.0));
        pet.release(&s);
        assert_eq!(pet.state, State::Fall);
        for _ in 0..30 * 5 {
            pet.update(&world(0), 1.0 / 30.0, &s);
        }
        assert_eq!(pet.y, 1032.0);
    }
}
