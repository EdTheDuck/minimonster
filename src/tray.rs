//! Tray icon and menu.

use crate::db::Stats;
use crate::watcher::{Report, SOURCES};
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum Action {
    ToggleVisible,
    TogglePause,
    Home,
    ToggleAutostart,
    ToggleWalkOnWindows,
    ToggleProxy,
    OpenDataFolder,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    today: MenuItem,
    sources: Vec<MenuItem>,
    local: MenuItem,
    stats: Submenu,
    week: MenuItem,
    all: MenuItem,
    breakdown: MenuItem,
    models: Vec<MenuItem>,
    model_rows: Vec<(String, i64)>,
    errors: MenuItem,
    uncounted: MenuItem,
    show: MenuItem,
    pause: MenuItem,
    home: MenuItem,
    autostart: CheckMenuItem,
    walk_on_windows: CheckMenuItem,
    proxy: CheckMenuItem,
    data: MenuItem,
    quit: MenuItem,
}

/// Position of the first model row inside the Stats submenu.
const MODELS_AT: usize = 6;

impl Tray {
    pub fn new(autostart_on: bool, walk_on_windows_on: bool, proxy_on: bool) -> Result<Tray, String> {
        let info = |text: &str| MenuItem::new(text, false, None);
        let sep = PredefinedMenuItem::separator;

        let today = info("Today: scanning logs...");
        let sources: Vec<MenuItem> = SOURCES.iter().map(|s| info(&format!("    {}: ...", s.label))).collect();
        let week = info("Last 7 days: ...");
        let all = info("All time: ...");
        let breakdown = info("Today: ...");
        let errors = info("Unreadable log records: 0");
        let uncounted = info("Local model replies without counts: 0");
        let local = info("    Local models: proxy off");
        let stats = Submenu::with_items(
            "Stats",
            true,
            &[&week, &all, &sep(), &breakdown, &sep(), &info("Top models, last 7 days:"), &sep(), &errors, &uncounted],
        )
        .map_err(|e| e.to_string())?;

        let show = MenuItem::new("Hide pet", true, None);
        let pause = MenuItem::new("Pause", true, None);
        let home = MenuItem::new("Bring pet home", true, None);
        let walk_on_windows = CheckMenuItem::new("Walk on windows", true, walk_on_windows_on, None);
        let proxy = CheckMenuItem::new("Local model proxy", true, proxy_on, None);
        let autostart = CheckMenuItem::new("Start with Windows", true, autostart_on, None);
        let data = MenuItem::new("Open data folder", true, None);
        let quit = MenuItem::new("Quit", true, None);

        let mut items: Vec<&dyn IsMenuItem> = vec![&today];
        items.extend(sources.iter().map(|s| s as &dyn IsMenuItem));
        items.push(&local);
        let (s1, s2, s3) = (sep(), sep(), sep());
        items.extend([&stats as &dyn IsMenuItem, &s1, &show, &pause, &home, &s2, &walk_on_windows, &proxy, &autostart, &data, &s3, &quit]);
        let menu = Menu::with_items(&items).map_err(|e| e.to_string())?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("MiniMonster: scanning logs...")
            // Resource 1 is the app icon build.rs embeds; no size means the tray's own size for this DPI.
            .with_icon(Icon::from_resource(1, None).map_err(|e| e.to_string())?)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Tray {
            icon,
            today,
            sources,
            local,
            stats,
            week,
            all,
            breakdown,
            models: Vec::new(),
            model_rows: Vec::new(),
            errors,
            uncounted,
            show,
            pause,
            home,
            autostart,
            walk_on_windows,
            proxy,
            data,
            quit,
        })
    }

    pub fn poll(&self) -> Vec<Action> {
        let mut out = Vec::new();
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = ev {
                out.push(Action::ToggleVisible);
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = ev.id();
            let action = if id == self.show.id() {
                Action::ToggleVisible
            } else if id == self.pause.id() {
                Action::TogglePause
            } else if id == self.home.id() {
                Action::Home
            } else if id == self.autostart.id() {
                Action::ToggleAutostart
            } else if id == self.walk_on_windows.id() {
                Action::ToggleWalkOnWindows
            } else if id == self.proxy.id() {
                Action::ToggleProxy
            } else if id == self.data.id() {
                Action::OpenDataFolder
            } else if id == self.quit.id() {
                Action::Quit
            } else {
                continue;
            };
            out.push(action);
        }
        out
    }

    pub fn set_labels(&self, visible: bool, paused: bool, autostart: bool, walk_on_windows: bool, proxy: bool) {
        self.show.set_text(if visible { "Hide pet" } else { "Show pet" });
        self.pause.set_text(if paused { "Resume" } else { "Pause" });
        self.autostart.set_checked(autostart);
        self.walk_on_windows.set_checked(walk_on_windows);
        self.proxy.set_checked(proxy);
    }

    pub fn set_report(&mut self, r: &Report) {
        if r.failed {
            self.today.set_text("Token tracking stopped (see log)");
            let _ = self.icon.set_tooltip(Some("MiniMonster: token tracking stopped"));
            return;
        }
        if let Some(pct) = r.progress {
            self.today.set_text(format!("Today: reading logs {pct}%..."));
            let _ = self.icon.set_tooltip(Some(format!("MiniMonster: reading logs {pct}%")));
            return;
        }
        let s = &r.stats;
        self.today.set_text(format!("Today: {} tokens", fmt_tokens(s.today.total())));
        let _ = self.icon.set_tooltip(Some(format!("MiniMonster: today {} tokens", fmt_tokens(s.today.total()))));
        for ((item, src), found) in self.sources.iter().zip(&SOURCES).zip(r.found) {
            let today = s.today_by_source.iter().find(|(name, _)| name == src.db_name).map_or(0, |x| x.1);
            let value = if found || today > 0 { fmt_tokens(today) } else { src.missing.to_string() };
            item.set_text(format!("    {}: {value}", src.label));
        }
        self.week.set_text(format!("Last 7 days: {}", fmt_tokens(s.week.total())));
        self.all.set_text(format!("All time: {}", fmt_tokens(s.all.total())));
        self.breakdown.set_text(format!(
            "Today: in {} / out {} / cache read {} / cache write {}",
            fmt_tokens(s.today.input),
            fmt_tokens(s.today.output),
            fmt_tokens(s.today.cache_read),
            fmt_tokens(s.today.cache_write),
        ));
        self.errors.set_text(format!("Unreadable log records: {}", r.parse_errors));

        if self.model_rows != s.top_models {
            for item in self.models.drain(..) {
                let _ = self.stats.remove(&item);
            }
            for (i, (model, total)) in s.top_models.iter().enumerate() {
                let item = MenuItem::new(format!("    {model}: {}", fmt_tokens(*total)), false, None);
                let _ = self.stats.insert(&item, MODELS_AT + i);
                self.models.push(item);
            }
            self.model_rows = s.top_models.clone();
        }
    }
}

impl Tray {
    /// The local models line: today's proxied tokens, or why there are none.
    pub fn set_local(&self, stats: &Stats, proxy_on: bool, error: Option<&str>) {
        let today: i64 = stats
            .today_by_source
            .iter()
            .filter(|(s, _)| s == "ollama" || s == "lmstudio")
            .map(|x| x.1)
            .sum();
        let value = match (error, proxy_on) {
            (Some(e), _) => format!("proxy off, {e}"),
            (None, true) => fmt_tokens(today),
            (None, false) if today > 0 => format!("{} (proxy off)", fmt_tokens(today)),
            (None, false) => "proxy off".to_string(),
        };
        self.local.set_text(format!("    Local models: {value}"));
        let n = crate::proxy::UNCOUNTED.load(std::sync::atomic::Ordering::Relaxed);
        self.uncounted.set_text(format!("Local model replies without counts: {n}"));
    }
}

pub fn fmt_tokens(n: i64) -> String {
    let f = n as f64;
    if f >= 1e9 {
        format!("{:.2}B", f / 1e9)
    } else if f >= 1e6 {
        format!("{:.2}M", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.1}k", f / 1e3)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_format() {
        let f = super::fmt_tokens;
        assert_eq!([f(0), f(999), f(1_250), f(123_456), f(1_240_000), f(3_500_000_000)], ["0", "999", "1.2k", "123.5k", "1.24M", "3.50B"]);
    }
}
