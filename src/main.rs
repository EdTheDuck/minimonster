#![windows_subsystem = "windows"]

mod config;
mod db;
mod fireworks;
mod parsers;
mod pet;
mod proxy;
mod sprite;
mod tray;
mod watcher;
mod win32;

use pet::{Pet, World};
use sprite::Sheet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tray::{Action, Tray};
use win32::{Event, LayeredWindow};

fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("MiniMonster")
}

pub fn log(msg: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("minimonster.log")) {
        let _ = writeln!(f, "{secs} {msg}");
    }
}

/// A level-up show in progress: one click-through window per burst while it's alive.
struct Fireworks {
    started: Instant,
    show: fireworks::Show,
    scale: u32,
    windows: Vec<Option<LayeredWindow>>,
    buf: Vec<u32>,
}

struct App {
    win: LayeredWindow,
    /// Level last shown; None until the first stats arrive, so startup never celebrates.
    level: Option<u32>,
    fireworks: Option<Fireworks>,
    tray: Tray,
    sheet: Sheet,
    pet: Pet,
    scale: u32,
    walk_on_windows: bool,
    // ponytail: window scan refreshed at 4 Hz, not per tick; a window that moves in
    // between is noticed up to 250 ms late. Scan per tick if that ever shows.
    platforms: (Instant, Vec<pet::Platform>),
    reports: Receiver<watcher::Report>,
    stats: db::Stats,
    proxy_wanted: bool,
    proxy: Option<proxy::Proxy>,
    proxy_error: Option<String>,
    proxy_routes: Vec<proxy::Route>,
    proxied: Sender<parsers::UsageEvent>,
    buf: Vec<u32>,
    last_drawn: Option<(usize, i32, i32, u32, bool, u32)>,
    last_tick: Instant,
    since_topmost: f32,
    since_fullscreen_check: f32,
    user_hidden: bool,
    fullscreen: bool,
    paused: bool,
}

impl App {
    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Tick => self.tick(),
            Event::MouseDown => {
                self.win.capture();
                self.pet.grab(win32::cursor_pos(), &self.sheet);
                self.draw(true);
            }
            Event::MouseMove => {
                self.pet.drag_to(win32::cursor_pos());
                self.draw(false);
            }
            Event::MouseUp => {
                if self.pet.state == pet::State::Dragged {
                    self.win.release_capture();
                    self.pet.release(&self.sheet);
                }
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;

        for action in self.tray.poll() {
            match action {
                Action::ToggleVisible => self.user_hidden = !self.user_hidden,
                Action::TogglePause => self.paused = !self.paused,
                Action::Home => {
                    let m = win32::primary_monitor();
                    self.pet.respawn(m.work, &self.sheet);
                    self.user_hidden = false;
                    self.paused = false;
                }
                Action::ToggleAutostart => win32::set_autostart(!win32::autostart_enabled()),
                Action::ToggleProxy => {
                    self.proxy_wanted = !self.proxy_wanted;
                    config::save_value(&data_dir().join("config.toml"), "local_model_proxy", &self.proxy_wanted.to_string());
                    self.apply_proxy();
                }
                Action::ToggleWalkOnWindows => {
                    self.walk_on_windows = !self.walk_on_windows;
                    config::save_value(&data_dir().join("config.toml"), "walk_on_windows", &self.walk_on_windows.to_string());
                }
                Action::OpenDataFolder => win32::open_folder(&data_dir()),
                Action::Quit => return win32::quit(),
            }
            self.tray.set_labels(!self.user_hidden, self.paused, win32::autostart_enabled(), self.walk_on_windows, self.proxy_wanted);
            self.last_drawn = None;
        }
        if let Some(r) = self.reports.try_iter().last() {
            self.tray.set_report(&r);
            if r.progress.is_none() && !r.failed {
                self.stats = r.stats;
                self.tray.set_local(&self.stats, self.proxy.is_some(), self.proxy_error.as_deref());
                let level = pet::level_for_xp(self.stats.pet_xp);
                if self.level.is_some_and(|old| level > old) {
                    self.start_fireworks();
                }
                self.level = Some(level);
            }
        }

        self.since_fullscreen_check += dt;
        if self.since_fullscreen_check >= 1.0 {
            self.since_fullscreen_check = 0.0;
            self.fullscreen = win32::fullscreen_busy();
        }

        let visible = !self.user_hidden && !self.fullscreen;
        let active = visible && !self.paused;
        self.win.set_timer_ms(if active || self.fireworks.is_some() { 33 } else { 250 });
        if !visible {
            self.win.set_visible(false);
            self.last_drawn = None;
            self.fireworks = None;
            return;
        }

        self.since_topmost += dt;
        if self.since_topmost >= 2.0 {
            self.since_topmost = 0.0;
            self.win.keep_topmost();
        }

        if active {
            let m = win32::monitor_at(self.pet.x as i32, self.pet.y as i32 - 1);
            let world = World {
                monitor: m.rect,
                ground_y: m.work.bottom,
                scale: scale_for(self.scale, m.dpi) as f32,
                user_idle_secs: win32::user_idle_secs(),
                platforms: if self.walk_on_windows && self.pet.needs_platforms() {
                    if self.platforms.0.elapsed() >= Duration::from_millis(250) {
                        self.platforms = (Instant::now(), win32::platforms(self.pet.x as i32));
                    }
                    self.platforms.1.clone()
                } else {
                    Vec::new()
                },
            };
            self.pet.update(&world, dt, &self.sheet);
        }
        self.draw(false);
        self.win.set_visible(true);
        self.update_fireworks();
    }

    /// Three seconds of fireworks on the monitor the pet is on.
    fn start_fireworks(&mut self) {
        if self.user_hidden || self.fullscreen {
            return;
        }
        let m = win32::monitor_at(self.pet.x as i32, self.pet.y as i32 - 1);
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        let show = fireworks::Show::new(m.work, scale_for(self.scale, m.dpi), seed);
        let windows = show.bursts.iter().map(|_| None).collect();
        self.fireworks = Some(Fireworks { started: Instant::now(), show, scale: scale_for(self.scale, m.dpi), windows, buf: Vec::new() });
    }

    fn update_fireworks(&mut self) {
        let Some(fw) = &mut self.fireworks else { return };
        let t = fw.started.elapsed().as_secs_f32();
        if t >= fireworks::DURATION {
            self.fireworks = None;
            return;
        }
        let side = (fireworks::CANVAS * fw.scale) as i32;
        for (burst, window) in fw.show.bursts.iter().zip(&mut fw.windows) {
            let age = t - burst.start;
            if !(0.0..fireworks::LIFE).contains(&age) {
                *window = None; // not popped yet, or done: no window
                continue;
            }
            burst.draw(age, fw.scale, &mut fw.buf);
            let fresh = window.is_none();
            if fresh {
                match LayeredWindow::new(side, side, true) {
                    Ok(w) => *window = Some(w),
                    Err(e) => {
                        log(&format!("firework window: {e}"));
                        continue;
                    }
                }
            }
            let Some(w) = window else { continue };
            w.present(&fw.buf, burst.x - side / 2, burst.y - side / 2);
            if fresh {
                w.set_visible(true);
                self.win.keep_topmost(); // the pet stays in front of the sparks
            }
        }
    }

    /// Starts or stops the proxy to match `proxy_wanted`.
    fn apply_proxy(&mut self) {
        self.proxy_error = None;
        if !self.proxy_wanted {
            self.proxy = None;
        } else if self.proxy.is_none() {
            match proxy::start(&self.proxy_routes, self.proxied.clone()) {
                Ok(p) => {
                    log(&format!("local model proxy listening on 127.0.0.1 ports {:?}", p.ports));
                    self.proxy = Some(p);
                }
                Err(e) => {
                    log(&format!("local model proxy: {e}"));
                    self.proxy_error = Some(e.to_string());
                }
            }
        }
        self.tray.set_local(&self.stats, self.proxy.is_some(), self.proxy_error.as_deref());
    }

    fn draw(&mut self, force: bool) {
        let m = win32::monitor_at(self.pet.x as i32, self.pet.y as i32 - 1);
        let scale = scale_for(self.scale, m.dpi);
        let flip = !self.pet.facing_right;
        let level = pet::level_for_xp(self.stats.pet_xp);
        let key = (self.pet.frame(), self.pet.x as i32, self.pet.y as i32, scale, flip, level);
        if !force && self.last_drawn == Some(key) {
            return;
        }
        self.last_drawn = Some(key);
        let (w, h) = self.sheet.render(self.pet.frame(), scale, flip, &format!("lvl: {level}"), &mut self.buf);
        let (w, h) = (w as i32, h as i32);
        if let Err(e) = self.win.resize(w, h) {
            return log(&format!("resize failed: {e}"));
        }
        // The label sits above the head: the window grows upward, feet stay put.
        self.win.present(&self.buf, self.pet.x as i32 - w / 2, self.pet.y as i32 - h);
    }
}

fn scale_for(base: u32, dpi: u32) -> u32 {
    ((base as f32 * dpi as f32 / 96.0).round() as u32).max(1)
}

fn main() {
    win32::init_dpi();
    let Some(_instance) = win32::single_instance() else { return };
    let _ = std::fs::create_dir_all(data_dir());
    let log_path = data_dir().join("minimonster.log");
    if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::remove_file(&log_path);
    }
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
    win32::fix_autostart_path();
    let cfg = config::load(&data_dir().join("config.toml"));
    let (tx, reports) = channel();
    let (proxied, proxied_rx) = channel();
    watcher::spawn(data_dir().join("minimonster.db"), cfg.roots(), Duration::from_secs(cfg.poll_secs.max(1)), tx, proxied_rx);

    let sheet = Sheet::load(include_bytes!("../assets/imp.png"), include_str!("../assets/imp.json"))
        .expect("embedded sprite sheet is valid (checked by tests)");
    let tray = match Tray::new(win32::autostart_enabled(), cfg.walk_on_windows, cfg.local_model_proxy) {
        Ok(t) => t,
        Err(e) => return log(&format!("tray icon failed: {e}")),
    };
    let win = match LayeredWindow::new(64, 64, false) {
        Ok(w) => {
            w.set_timer_ms(33);
            w
        }
        Err(e) => return log(&format!("pet window failed: {e}")),
    };

    let m = win32::primary_monitor();
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let span = (m.work.right - m.work.left).max(1) as u64;
    let spawn_x = m.work.left as f32 + (seed % span) as f32;
    let pet = Pet::new(spawn_x, m.work.top as f32 + 1.0, seed, &sheet);

    let mut app = App {
        win,
        tray,
        sheet,
        pet,
        level: None,
        fireworks: None,
        scale: cfg.scale.max(1),
        walk_on_windows: cfg.walk_on_windows,
        platforms: (Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now), Vec::new()),
        reports,
        stats: db::Stats::default(),
        proxy_wanted: cfg.local_model_proxy,
        proxy: None,
        proxy_error: None,
        proxy_routes: cfg.proxy_routes(),
        proxied,
        buf: Vec::new(),
        last_drawn: None,
        last_tick: Instant::now(),
        since_topmost: 0.0,
        since_fullscreen_check: 1.0,
        user_hidden: false,
        fullscreen: false,
        paused: false,
    };
    app.apply_proxy();
    app.draw(true);
    app.win.set_visible(true);
    log("started");
    drop(win32::run(Box::new(move |ev| app.handle(ev))));
}
