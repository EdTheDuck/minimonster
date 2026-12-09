# MiniMonster MVP design

Status: draft v0.1, 2026-12-09
Platform: Windows 10 and 11, x64. macOS and Linux come later (section 13).
Language: Rust, stable toolchain.

## 1. Summary

MiniMonster is a desktop pet. A small pixel-art monster walks back and forth on top of the Windows taskbar. It sits, looks around and naps. You can pick it up with the mouse and drop it on other windows, and it walks along their title bars until it falls off. The app has no main window. Every control lives in the tray icon.

In the background the app records how many tokens the user's AI tools consume. Sources are Claude Code, OpenAI Codex CLI and Gemini CLI, read from their local log files, plus Ollama and LM Studio through an opt-in local proxy. The MVP only stores and displays this data. Later versions turn it into gameplay (section 12), so the data model is built for that from day one.

## 2. Scope

### MVP goals

- The monster walks along the taskbar on whichever monitor it is on, drawn at the right size for that monitor's DPI.
- Idle behaviors include stand, sit, look around, yawn and sleep. The monster also falls asleep when the user has been away from the keyboard.
- Drag and drop with gravity. A dropped monster lands on the taskbar or on a window's title bar, walks along it and falls off the end.
- A `lvl: X` label above the monster's head, rising from 1 to 100 as tokens are spent, with 3 seconds of fireworks at each level-up (section 7.1).
- A tray icon shows token stats and holds every control. The pet has no taskbar button and no Alt+Tab entry.
- A token ledger in SQLite, fed by log parsers for Claude Code, Codex CLI and Gemini CLI, plus an opt-in localhost proxy for Ollama and LM Studio.
- A single portable exe, with an optional start-with-Windows toggle.

### Not in the MVP

- Gameplay driven by tokens beyond the level: needs, evolution, unlockables, reactions. The data model leaves room for them.
- The monster jumping up onto windows by itself, or climbing walls and window sides.
- The monster walking from one monitor to the next on its own.
- macOS and Linux.
- A settings window. Settings are a TOML file plus tray toggles.
- Sound.
- Dollar cost estimates.
- Tools that keep no readable local usage data: Claude and ChatGPT web or desktop apps, GitHub Copilot, Cursor.

## 3. Decisions

| Topic | Decision |
|---|---|
| Token capture | Read each tool's local log files, one parser per tool |
| Tools in MVP | Claude Code, Codex CLI, Gemini CLI, Ollama, LM Studio |
| Local models | Opt-in localhost proxy, off by default |
| What tokens do in MVP | Recorded, shown as stats, and turned into the pet's level (added after M7) |
| Behaviors | Walk, idle set, drag and drop, landing on windows |
| Window walking | Land and fall only. The monster never jumps up on its own |
| Multiple monitors | The monster stays on the monitor it was dropped on |
| Character | Fuzzy horned monster from the user's six-pose reference art, 64x64 frames, Aseprite source |
| Rendering | Win32 layered window through the `windows` crate |
| Install | Portable exe. Tray toggle for autostart, off by default |
| Plan data model for | Needs and stats, growth, unlockables, multiple pets |

## 4. User experience

### 4.1 First run

The user runs `minimonster.exe`. A tray icon appears and the monster drops from the top of the primary monitor at a random x position, then lands on the taskbar or on a window in its path. The token watcher backfills existing log history on a background thread. Until it finishes, the tray tooltip reads `MiniMonster: scanning logs...`.

### 4.2 The monster on screen

- Art is 64x64 per frame, drawn with nearest-neighbor scaling at an integer scale. Scale is `config.scale * dpi / 96`, rounded, minimum 1. With the default `scale = 1` the monster is 64 px at 100% DPI and 128 px at 150%, since 1.5 rounds up to 2.
- It stays on top of other windows and never takes keyboard focus.
- Clicks on transparent pixels go to whatever is underneath. Only the monster's opaque pixels catch the mouse.
- It hides while a fullscreen game, video or presentation runs, and comes back after.

### 4.3 Tray icon

Double-clicking the icon toggles the monster between shown and hidden. Right-click opens the menu:

```
MiniMonster
-----------------------------
Today: 1.24M tokens
   Claude Code      1.10M
   Codex CLI         120k
   Gemini CLI         18k
   Local models        2k
Stats >   Last 7 days
          All time
          Top models
          Breakdown (in / out / cache)
-----------------------------
Hide pet
Pause
Bring pet home
-----------------------------
[x] Walk on windows
[ ] Local model proxy
[ ] Start with Windows
Open data folder
-----------------------------
Quit
```

The tooltip shows `MiniMonster: today 1.24M tokens`. Windows cuts tooltips off at 127 characters, so it carries one line only. A source whose logs can't be found shows `not found` in place of a number. Gemini CLI shows `telemetry off (see README)` until the user turns on its file telemetry (section 9.6).

"Pause" freezes the monster where it is. "Bring pet home" drops it from the top of the primary monitor, for when it gets lost.

## 5. Architecture

One process. The main thread owns all UI. A watcher thread does file I/O. A proxy thread runs only while the proxy is on.

```
main thread: Win32 message loop
  pet window (layered, topmost)    WM_TIMER at ~30 Hz: tick pet logic, present frame
  tray icon and menu (tray-icon)   menu events drained on each tick
  stats channel (mpsc)             latest stats from the watcher, drained on each tick

watcher thread
  every 5 s: scan log files, parse new bytes, upsert SQLite, recompute stats, send if changed

proxy thread (only when enabled)
  tokio current-thread runtime, one hyper listener per route, usage events sent to the watcher
```

Only the watcher writes to SQLite. The proxy sends its usage events to the watcher over a channel, and the watcher saves them on its next poll, so they reach the tray within one poll interval. WAL mode lets other programs read the database while the app runs. The main thread never opens the database. It shows whatever stats the watcher last sent.

### 5.1 Source layout

```
src/
  main.rs       entry, single-instance check, message loop, tick
  pet.rs        behavior state machine and physics. Pure logic, no Win32 calls
  sprite.rs     loads the Aseprite sheet and JSON, frame lookup, flip, scale
  win32.rs      layered window, present, monitors, window platforms,
                fullscreen check, user idle time, autostart, mutex
  tray.rs       tray icon and menu
  config.rs     config.toml load and save
  db.rs         schema, migrations, upserts, stats queries
  watcher.rs    poll loop, file cursors, dispatch to parsers
  parsers/
    claude.rs   bytes in, usage events out; unit tests with fixture lines
    codex.rs
    gemini.rs
    local.rs    Ollama and LM Studio replies, as seen by the proxy
  proxy.rs      local model proxy
build.rs        embeds the icon and version info in the exe
assets/
  imp.png, imp.json   sprite sheet and frame data, compiled into the exe
  icon.ico            tray and exe icon
  src/imp.aseprite    editable art source
  src/imp_poses.png   the six reference poses at native pixel size
  src/build_imp.py    built the sheet from imp_poses.png
```

Porting relies on one rule: `pet.rs` never calls the OS. Each tick, `main.rs` builds a `World` snapshot from `win32.rs` calls and hands it to the pet logic. The pet logic returns a position and a frame.

```rust
pub struct World {
    pub monitor: Rect,            // physical pixels, monitor the monster is on
    pub ground_y: i32,            // bottom of that monitor's work area
    pub platforms: Vec<Platform>, // window top edges, filled only when needed
    pub user_idle_secs: u32,
    pub dt: f32,                  // seconds since last tick, measured
}

pub struct Platform {
    pub id: u64, // window handle as a number
    pub y: i32,
    pub x0: i32,
    pub x1: i32,
}
```

A macOS or Linux port adds `macos.rs` or `linux.rs` with the same functions, picked with `#[cfg]`. There is no platform trait until a second platform exists.

### 5.2 Crates

| Crate | Used for |
|---|---|
| `windows` | Win32 calls |
| `tray-icon` | Tray icon and menu (re-exports `muda`). Also covers macOS and Linux later |
| `png` | Decoding the sprite sheet and icon |
| `serde`, `serde_json` | Log parsing, Aseprite JSON |
| `toml` | Config file |
| `rusqlite` with `bundled` | Token ledger |
| `hyper`, `hyper-util`, `http-body-util`, `tokio` (`rt`, `net`) | Local model proxy |
| `winresource` (build dependency) | Exe icon and version info |

Deliberately left out:

- `chrono`, because SQLite date functions handle local-day grouping of ISO-8601 UTC strings.
- `rand`, because a clock-seeded 64-bit xorshift is enough to pick idle animations.
- A logging framework. The app appends to its own log file.
- `dirs`, because `%APPDATA%` and `%USERPROFILE%` come from environment variables.
- `notify`, because polling is simpler (section 9.3).

## 6. Pet window (Win32)

- Create a `WS_POPUP` window with `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`. `WS_EX_TOOLWINDOW` keeps it out of the taskbar and Alt+Tab. `WS_EX_NOACTIVATE`, plus returning `MA_NOACTIVATE` from `WM_MOUSEACTIVATE`, leaves focus with the user's app.
- To present a frame, copy the scaled and possibly mirrored frame into a 32-bit premultiplied-alpha DIB section. Then call `UpdateLayeredWindow` with `ULW_ALPHA` and `AC_SRC_ALPHA`, passing the new position. One call updates pixels and position.
- Windows hit-tests layered windows by alpha, so pixels with alpha 0 pass the mouse through. Click-through needs no code of its own.
- Window size is frame size times scale. It changes only when the scale changes after a move to a monitor with different DPI.
- Call `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` first thing in `main`, so every coordinate is in physical pixels. Get each monitor's DPI from `GetDpiForMonitor`.
- Every 2 s, call `SetWindowPos(HWND_TOPMOST, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`. Other topmost windows and the taskbar can rise above the monster, and this puts it back.
- Every 1 s, call `SHQueryUserNotificationState`. On `QUNS_BUSY`, `QUNS_RUNNING_D3D_FULL_SCREEN` or `QUNS_PRESENTATION_MODE`, hide the monster until the state clears.
- `SetTimer` asks for 33 ms, but Windows timers have about 15.6 ms resolution. The tick measures real elapsed time with `Instant` and physics uses that `dt`.
- Present only when the frame or position changed. A sleeping monster at 300 ms per frame costs almost nothing. While the monster is hidden or paused the timer drops to 4 Hz, enough to drain menu events.

### 6.1 Ground and monitors

- Ground is the bottom of the work area (`rcWork.bottom` from `GetMonitorInfoW`) of the monster's monitor. With the taskbar at the bottom, that is the taskbar's top edge. This needs no taskbar API and also works for the taskbars Windows 11 shows on secondary monitors.
- With an auto-hide taskbar, the work area is the whole monitor, so the monster walks on the bottom edge of the screen. That is accepted.
- With the taskbar on the top or a side (Windows 10), the monster walks on the bottom of the screen. That is accepted for the MVP.
- While walking on the ground, the monster turns around at the monitor's left and right edges.
- The monster's monitor is `MonitorFromPoint(feet, MONITOR_DEFAULTTONEAREST)`, rechecked each time it lands. "Stays where dropped" needs nothing more.
- On `WM_DISPLAYCHANGE`, or `WM_SETTINGCHANGE` with `SPI_SETWORKAREA`, recompute ground and scale. If the monster is no longer on any monitor, bring it home.

### 6.2 Window platforms

Window tops count as platforms while the monster is falling or standing on one. `win32.rs` builds the list with `EnumWindows`. A window qualifies when it:

- is visible and not minimized (`IsWindowVisible`, `IsIconic`)
- is not cloaked (`DwmGetWindowAttribute(DWMWA_CLOAKED)`). This drops UWP ghost windows and windows on other virtual desktops
- is not a tool window and not the pet window
- is at least 100 px wide and 50 px tall

Its top edge comes from `DWMWA_EXTENDED_FRAME_BOUNDS`. `GetWindowRect` includes the invisible resize border on Windows 10 and 11, which would leave the monster floating about 7 px above the visible edge.

A window covered by another window must not count where it is covered. At a given x, the platform is valid only if `GetAncestor(WindowFromPoint(x, top + 2), GA_ROOT)` is that same window. The test point sits just below the monster's feet, outside the pet window's rectangle, so the monster never hits itself.

While falling, the monster lands on the highest platform that its feet crossed during this tick, where the monster's center x lies within the platform and passes the visibility test. The ground is always the last platform.

While standing on a window, each tick re-runs the same test at the monster's center x. The monster falls when:

- it walks past the window's edge (it walks off rather than turning around, as eSheep does)
- the window closes, minimizes or becomes covered at that spot
- the window's top edge moves. A window dragged sideways keeps its top y, so the monster stays on it while it is still underneath

Riding along with a moving window comes after the MVP.

`walk_on_windows` in the config, toggled from the tray, turns all of this off and leaves only the ground.

Cost: the scan runs only while the monster is falling or on a window. It checks each window's plain rectangle first and calls DWM only for windows under the monster. One scan takes 0.1 to 1 ms. Scanning on every tick cost 2.2% of a core, so the list is cached for 250 ms. That brought the whole app, standing on a window, down to 0.7%. A window that moves gets noticed up to 250 ms late.

## 7. Pet behavior

`pet.rs` holds a state machine. Timing values and weights are constants in that file, not config. They get tuned in M3.

| State | Animation tag | Entered from | Leads to |
|---|---|---|---|
| Walk | `walk` | Stand, Land | Stand, Sit or LookAround after 3 to 12 s. Fall at a window edge |
| Stand | `idle` | Walk, LookAround, Land, Sleep | Walk, Sit, LookAround |
| LookAround | `look` | Stand | Stand |
| Sit | `sit_down`, then `sit` | Stand | Stand (`sit_down` played in reverse), or Yawn after 60 s or more |
| Yawn | `yawn` | Sit, or user idle over 5 min | Sleep |
| Sleep | `sleep` | Yawn | Stand when user input returns, or after a 20 to 60 s nap if the user is active |
| Dragged | `dragged` | Mouse down on the monster, from any state | Fall |
| Fall | `fall` | Release, walking off a window, platform gone | Land |
| Land | `land` | Touching a platform | Stand |

- User idle time comes from `GetLastInputInfo`.
- Walk speed is 24 art pixels per second times scale. Gravity and terminal velocity scale the same way.
- The art faces right. The renderer mirrors it when walking left.

Drag and drop:

1. On `WM_LBUTTONDOWN` (only opaque pixels receive it), call `SetCapture`, store the grab offset and enter Dragged.
2. On `WM_MOUSEMOVE` while captured, move the window so the grab point follows the cursor, clamped to the virtual screen.
3. On `WM_LBUTTONUP` or `WM_CAPTURECHANGED`, release capture and enter Fall with zero velocity. Throwing with horizontal momentum comes after the MVP.

### 7.1 Level

A `lvl: X` label floats above the monster's head. The level starts at 1 and rises as tokens are spent, up to 100.

XP counts tokens spent since the pet was born (`pet.born_at`), so a long log history doesn't hand a new pet dozens of levels. Cache reads count a tenth:

**XP = input + output + cache writes + cache reads / 10**

The weighting matters. On the dev machine, 97.5% of all tokens were cache reads, Claude Code re-reading its context on every turn. Counted in full, they would decide nearly every level and dwarf any tool without a cache. Providers bill cache reads at about a tenth of fresh input, so XP follows what the tokens cost. The ledger keeps raw counts, so the weighting can change later without migrating data.

The XP total needed to reach level L is **100,000 x (L - 1)^2.5** (`pet::xp_for_level`). The curve was tuned on the dev machine's history: 60 active days since July, 2.8B XP in all, 25M XP on a median day and 47M on an average one. Early levels come in minutes and hours, so the label moves while the user watches. Level 100 takes about a year of heavy daily use, and light users keep climbing for years.

XP total needed for each level:

| Levels | +0 | +1 | +2 | +3 | +4 | +5 | +6 | +7 | +8 | +9 |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 to 10 | 0 | 100k | 566k | 1.56M | 3.20M | 5.59M | 8.82M | 13.0M | 18.1M | 24.3M |
| 11 to 20 | 31.6M | 40.1M | 49.9M | 60.9M | 73.3M | 87.1M | 102.4M | 119.2M | 137.5M | 157.4M |
| 21 to 30 | 178.9M | 202.1M | 227.0M | 253.7M | 282.2M | 312.5M | 344.7M | 378.8M | 414.9M | 452.9M |
| 31 to 40 | 493.0M | 535.1M | 579.3M | 625.6M | 674.1M | 724.7M | 777.6M | 832.7M | 890.1M | 949.9M |
| 41 to 50 | 1.01B | 1.08B | 1.14B | 1.21B | 1.28B | 1.36B | 1.44B | 1.51B | 1.60B | 1.68B |
| 51 to 60 | 1.77B | 1.86B | 1.95B | 2.04B | 2.14B | 2.24B | 2.35B | 2.45B | 2.56B | 2.67B |
| 61 to 70 | 2.79B | 2.91B | 3.03B | 3.15B | 3.28B | 3.41B | 3.54B | 3.67B | 3.81B | 3.95B |
| 71 to 80 | 4.10B | 4.25B | 4.40B | 4.55B | 4.71B | 4.87B | 5.04B | 5.20B | 5.37B | 5.55B |
| 81 to 90 | 5.72B | 5.90B | 6.09B | 6.28B | 6.47B | 6.66B | 6.86B | 7.06B | 7.26B | 7.47B |
| 91 to 100 | 7.68B | 7.90B | 8.12B | 8.34B | 8.57B | 8.80B | 9.03B | 9.27B | 9.51B | 9.75B |

Time to reach, counting days with AI use:

| Level | XP total | Light use, 2M XP a day | Dev machine median day, 25M | Dev machine mean day, 47M |
|---|---|---|---|---|
| 2 | 100k | 1 h | 6 min | 3 min |
| 5 | 3.20M | 2 days | 3 h | 2 h |
| 10 | 24.3M | 12 days | 23 h | 12 h |
| 20 | 157.4M | 79 days | 6 days | 3 days |
| 30 | 452.9M | 226 days | 18 days | 10 days |
| 50 | 1.68B | 840 days | 66 days | 35 days |
| 75 | 4.71B | 2,355 days | 185 days | 99 days |
| 100 | 9.75B | 4,876 days | 382 days | 205 days |

Drawing: the label is a 5x7 pixel font with only the glyphs it needs (`l`, `v`, `:`, digits). It is white with a 1 px purple outline so it reads on light and dark backgrounds. It is rendered at art resolution, centered above the frame and scaled with it. It is never mirrored when the monster walks left. The pet window grows 9 art pixels taller to hold it, and the feet stay on its bottom row. The level updates whenever the watcher sends new stats, at most every poll.

Level-up fireworks: when the level rises, seven pixel-art bursts pop at random spots in the upper two thirds of the monitor the monster is on. They start staggered so the show lasts exactly 3 seconds. Details:

- **Each burst.** A white star flash, then an outer ring of 40 sparks and a slower, paler inner ring of 14. Sparks have short trails, slow with drag, droop with gravity, and twinkle out as they fade. The motion is a closed-form function of age in `fireworks.rs`, so it needs no state and is easy to test.
- **Windows.** Each burst is its own 128x128-art-pixel click-through layered window (`WS_EX_TRANSPARENT`), created when it pops and destroyed when it fades. A full-screen overlay would mean pushing about 33 MB per frame on a 4K monitor; each burst window is 256 KB.
- **When it fires.** The first stats after launch only set the level, so starting the app never celebrates. A hidden pet or a fullscreen app means no show, and hiding the pet mid-show ends it.
- **Checked live** by adding XP through the database: 7 bursts, up to 4 at once, visible for 3 seconds, all inside the monster's monitor.

## 8. Art

The character comes from the user's reference art, a sheet of six poses: front, side facing left, side facing right, back, sitting, and curled up asleep. It is a round lavender furball with small pink horns, big shiny eyes, pink cheeks, a smile with one fang, stubby arms, two toed feet and a short tail. A dark purple outline keeps it readable on dark and light taskbars.

How the sheet was made:

- `assets/src/imp_poses.png` holds the six poses at native pixel size, about 60x62 each, sharing one palette of 10 colors plus white. The reference had been resampled after drawing, so its art pixels sit on a 3.56 px pitch rather than a whole number. The extraction:
  - found that pitch with an FFT of the edge positions
  - found each pose's grid offset from where its edges line up
  - sampled the center of every cell
  - snapped all six poses to the shared palette
  - restored white cells enclosed by the outline (eye highlights, the fang)
  - stripped the grayish JPEG halo from the silhouette edges
  - dropped the printed "z z" from the sleeping pose, since the game animates its own
- `assets/src/build_imp.py` builds every frame from those poses with a few edits:
  - squash (drop lower-belly rows) and stretch (repeat one) for breathing, sitting and landing
  - two feet stepping in the side view (the visible foot plus a shaded copy behind it) and a wagging tail, for walking
  - eyes shifted or closed
  - an oval mouth for yawns and surprise
  - arms raised when dragged or falling
  - z's for sleep
- `assets/src/imp.aseprite` holds the same 41 frames with their tags and timings, made through the Aseprite MCP server. It is the source for hand edits from now on. Exporting it with the command below reproduces the sheet exactly, checked pixel for pixel.

Sheet rules:

- Frames are 64x64. The feet touch the bottom row and the body is centered horizontally. That convention is the anchor, so there are no per-frame offsets.
- Walk frames use the side pose facing right, and the renderer mirrors them for walking left. The look animation turns all the way around (front, left side, back, right side, front), so a mirrored copy just spins the other way.
- Each animation is an Aseprite tag. Frame durations come from Aseprite.
- Export with `aseprite -b assets/src/imp.aseprite --sheet assets/imp.png --data assets/imp.json --format json-array --list-tags`. The loader reads frame rectangles, durations and tags from the JSON.
- Both files are compiled into the exe with `include_bytes!`.

Animations:

| Tag | Frames | ms per frame | Loops |
|---|---|---|---|
| `walk` | 6 | 110 | yes |
| `idle` | 6 | 120 to 400, with one blink | yes |
| `look` | 6 | 120 to 500, a full turn | no |
| `sit_down` | 3 | 90 | no |
| `sit` | 2 | 500 to 600, sitting pose | yes |
| `yawn` | 5 | 120 to 500 | no |
| `sleep` | 4 | 450, curled-up pose | yes |
| `dragged` | 4 | 110 | yes |
| `fall` | 2 | 100 | yes |
| `land` | 3 | 90 | no |

That is 41 frames. Speeds and gravity in `pet.rs` are in art pixels, so they doubled when the art went from 32 to 64 pixels, which kept on-screen motion the same.

The icon, `assets/icon.ico`, comes from the user's icon art: the monster on a rounded orange square, at sizes from 16 to 256 px. `build.rs` embeds it in the exe as resource 1, with version info, and the tray loads that resource at the size the tray uses for the current DPI.

## 9. Token tracking

### 9.1 Rules

- The app stores counts only: source, model, timestamp, session id and token counts. It never stores or logs prompt text, response text, file paths from inside sessions, or project names.
- Parser structs declare only the fields they need. serde skips everything else without allocating it. Content still passes through memory while a line is parsed, and goes nowhere after.
- The app only reads other tools' files. It never writes, moves or locks them. Rust's `File::open` on Windows already shares read, write and delete access, so the tools keep writing and rotating their logs while the app reads.
- The proxy is the only network code, and it binds to `127.0.0.1` only.
- Every parser is a pure function from bytes to usage events, with unit tests built from real, scrubbed fixture lines.

### 9.2 Data model

```sql
PRAGMA journal_mode = WAL;
PRAGMA user_version = 1;   -- schema version, bumped by each migration

CREATE TABLE usage_event (
  id          INTEGER PRIMARY KEY,
  dedupe_key  TEXT    NOT NULL UNIQUE,
  source      TEXT    NOT NULL,  -- claude_code | codex | gemini | ollama | lmstudio
  model       TEXT,
  session_id  TEXT,
  ts          TEXT    NOT NULL,  -- ISO-8601 UTC, e.g. 2026-12-09T13:25:01.123Z
  input       INTEGER NOT NULL DEFAULT 0,  -- uncached input only
  output      INTEGER NOT NULL DEFAULT 0,  -- includes reasoning
  cache_read  INTEGER NOT NULL DEFAULT 0,
  cache_write INTEGER NOT NULL DEFAULT 0,
  reasoning   INTEGER NOT NULL DEFAULT 0   -- part of output, kept for display
);
CREATE INDEX usage_event_ts ON usage_event(ts);

CREATE TABLE file_cursor (
  path        TEXT    PRIMARY KEY,
  byte_offset INTEGER NOT NULL,  -- just past the last complete record
  state       TEXT               -- parser-owned, e.g. Codex's current model
);

CREATE TABLE pet (
  id      INTEGER PRIMARY KEY,
  species TEXT NOT NULL,  -- 'imp'
  name    TEXT,
  born_at TEXT NOT NULL   -- ISO-8601 UTC
);
```

Every parser normalizes counts the same way, because providers report them differently:

- `input` counts uncached input tokens only. OpenAI and Gemini include cached tokens in their input count, so their parsers subtract them out.
- `output` includes reasoning or thinking tokens. `reasoning` repeats that part for display.
- Total tokens = `input + output + cache_read + cache_write`.

Writes are upserts. `ON CONFLICT(dedupe_key) DO UPDATE` keeps the larger value of each count, so a record that appears twice, or grows between appearances, is counted once at its final size.

`usage_event` is an append-only ledger and every future feature reads from it. `pet.born_at` lets gameplay count only tokens spent after the monster hatched, while stats still show the full history from the first-run backfill.

Files live in `%APPDATA%\MiniMonster\`: `config.toml`, `minimonster.db` and `minimonster.log`.

### 9.3 Watcher

- The watcher polls every `poll_secs` (default 5). Polling is simpler than change notifications and copes with tools that rotate or rewrite files. On Windows, `std::fs::read_dir` returns size and modification time with no extra system call per file, so a scan of thousands of files stays cheap. If profiling ever says otherwise, switch to `notify`.
- For each file whose size is past its cursor, read from the cursor to the end, parse complete records only, and move the cursor past the last complete one. If the file is now smaller than the cursor, it was truncated or replaced, so restart at 0. Dedupe keys absorb the re-read.
- Each file's events and its cursor commit in one transaction, so a crash can neither count a record twice nor skip one.
- First run backfills all existing files through the same code path, starting at offset 0.
- Malformed records are skipped and counted. The log records the first failure per file. The count shows in the stats submenu as `Unreadable log records`.
- After each poll the watcher recomputes stats (today, last 7 days, all time, per source, top 5 models) and sends them to the main thread if they changed. "Today" uses local midnight via `datetime(ts, 'localtime')`.
- A missing log directory marks that source `not found`. The watcher keeps checking for it, since the user may install the tool later.

### 9.4 Claude Code

- Files are `%USERPROFILE%\.claude\projects\**\*.jsonl`, plus `$CLAUDE_CONFIG_DIR\projects` when that variable is set. The walk is recursive, so it also picks up subagent session files if Claude Code keeps them in subfolders.
- Read lines where `type == "assistant"` and `message.usage` exists.
- Fields used: `message.model`, `message.usage.input_tokens`, `output_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`, `timestamp`, `sessionId`, `message.id`, `requestId`.
- `dedupe_key = "cc:" + message.id + ":" + requestId`. Claude Code writes one line per content block of a response, all carrying the same ids, and the max-upsert collapses them.
- Skip lines whose counts are all zero, such as synthetic error messages.

### 9.5 Codex CLI

- Files are `%USERPROFILE%\.codex\sessions\YYYY\MM\DD\rollout-*.jsonl`, or `$CODEX_HOME\sessions` when that variable is set.
- Usage comes from lines where `type == "event_msg"`, `payload.type == "token_count"` and `payload.info` is not null. The parser uses `payload.info.last_token_usage` (`input_tokens`, `cached_input_tokens`, `output_tokens`, `reasoning_output_tokens`).
- The model comes from the latest `turn_context` line (`payload.model`) earlier in the file. The parser saves it in `file_cursor.state`, so a read that resumes mid-file still knows it.
- The session id comes from the file name.
- `dedupe_key = "cx:" + session_id + ":" + payload.info.total_token_usage.total_tokens`. The running total grows with every turn, so it identifies one. Codex sometimes repeats a `token_count` event, and the repeat produces the same key.
- Normalization: `input = input_tokens - cached_input_tokens`, `cache_read = cached_input_tokens`.
- Field names have changed between Codex versions. The fixture tests pin the version tested in M0.

### 9.6 Gemini CLI

Gemini CLI only writes usage to disk when telemetry is on with a file target. The app never edits Gemini's settings. The README tells the user to add this to `%USERPROFILE%\.gemini\settings.json`:

```json
{
  "telemetry": {
    "enabled": true,
    "target": "local",
    "otlpEndpoint": "",
    "outfile": "C:/Users/<you>/.gemini/telemetry.log",
    "logPrompts": false
  }
}
```

`logPrompts: false` keeps prompt text out of that file in the first place.

- The app reads the outfile, by default `%USERPROFILE%\.gemini\telemetry.log`, and the path can be changed in config.
- The file holds concatenated JSON objects that may span several lines each. The parser runs `serde_json::Deserializer::from_slice(..).into_iter::<Value>()` over the new bytes and moves the cursor to `byte_offset()` after the last complete object.
- Usage comes from `gemini_cli.api_response` records. Their attributes include `model`, `input_token_count`, `output_token_count`, `cached_content_token_count`, `thoughts_token_count`, `tool_token_count`, `prompt_id`, `session.id` and `event.timestamp`.
- `dedupe_key = "gm:" + session.id + ":" + prompt_id + ":" + event.timestamp`. One prompt can trigger several API calls, and the timestamp tells them apart.
- Normalization: `input = input_token_count - cached_content_token_count + tool_token_count`, `cache_read = cached_content_token_count`, `output = output_token_count + thoughts_token_count`, `reasoning = thoughts_token_count`. M0 checks this against real records.
- M0 also checks whether current Gemini CLI versions store per-session token counts under `%USERPROFILE%\.gemini\tmp\<project-hash>\`. If they do, the app reads those, and the telemetry setup step goes away.

### 9.7 Ollama and LM Studio proxy

The proxy is off by default and turned on from the tray. When on, the proxy thread starts a tokio current-thread runtime with one hyper listener per route:

| Route | Listens on | Forwards to |
|---|---|---|
| Ollama | `127.0.0.1:11435` | `127.0.0.1:11434` |
| LM Studio | `127.0.0.1:1235` | `127.0.0.1:1234` |

Ports are set in config. The user points clients at the proxy port, for example `OLLAMA_HOST=127.0.0.1:11435`, or base URL `http://127.0.0.1:1235/v1` for OpenAI-compatible clients. Users who would rather change no clients can move Ollama itself to another port and give the proxy 11434. The README explains that trade: clients then fail while MiniMonster isn't running.

- The proxy forwards requests and responses unchanged. It streams each chunk the moment it arrives, so streaming clients see no added delay.
- The response body is copied to a parser that never blocks forwarding. The parser handles these formats:
  - Ollama native (`/api/generate`, `/api/chat`): NDJSON when streamed. The final object with `"done": true` carries `model`, `prompt_eval_count` and `eval_count`.
  - OpenAI-compatible (`/v1/chat/completions`, `/v1/completions`, both servers): `model`, `usage.prompt_tokens` and `usage.completion_tokens`. An SSE stream carries usage only if the client sent `stream_options.include_usage`.
  - LM Studio's native REST API (`/api/v0/...`): its usage fields get confirmed in M0.
- A response with no counts adds to the `Local model replies without counts` number in stats. The proxy never guesses, and it never modifies requests, so it does not inject `include_usage`.
- `dedupe_key = "px:" + route + ":" + process_start_ms + ":" + counter`.
- Listeners bind to `127.0.0.1` only, never `0.0.0.0`. The proxy does not log headers or bodies.
- If a port is taken, the tray shows `Local models: proxy off, port 11435 in use` and the proxy stays off.

## 10. Configuration

`%APPDATA%\MiniMonster\config.toml` is created with defaults on first run:

```toml
scale = 2              # art pixels to screen pixels at 100% DPI
walk_on_windows = true
local_model_proxy = false
poll_secs = 5

# Extra log locations, scanned on top of the defaults
[paths]
claude_code = []
codex = []
gemini_telemetry = ""  # empty means %USERPROFILE%\.gemini\telemetry.log

# Ports for the local model proxy
[proxy]
ollama = { listen = 11435, upstream = 11434 }
lmstudio = { listen = 1235, upstream = 1234 }
```

- The tray toggles write `walk_on_windows` and `local_model_proxy` back to the file. Both are top-level keys, so saving one rewrites a single line and keeps the user's comments.
- Autostart lives only in the registry, at `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `MiniMonster` = quoted exe path. The tray checkmark reads the registry. At startup, if the value exists but points at another path, the app rewrites it, so moving the portable exe doesn't break autostart.
- If the config file fails to parse, the app logs the error and runs on defaults. It never overwrites the user's broken file.

## 11. Non-functional requirements

- CPU under 1% of one core, averaged, while walking. Near zero while asleep or hidden.
- Working set under 40 MB.
- Exe under 10 MB with no runtime dependencies. SQLite is bundled and the MSVC runtime is linked statically (`-C target-feature=+crt-static` in `.cargo/config.toml`).
- Monster visible within 1 s of launch. The backfill runs in the background.
- Single instance, enforced with a named mutex `Local\MiniMonster`. A second launch exits.
- No console window, via `#![windows_subsystem = "windows"]`.
- If explorer.exe restarts, the tray icon comes back. Windows broadcasts the `TaskbarCreated` message, and M0 checks whether `tray-icon` already handles it.
- A panic hook writes the panic message to `minimonster.log`.
- `minimonster.log` is truncated at startup once it passes 1 MB.

## 12. Later gameplay (not in the MVP)

The MVP doesn't build any of this. It only avoids blocking it.

- Needs and stats. Hunger, energy and mood get stored with a last-updated time, in a new `pet_stat(pet_id, key, value, updated_at)` table. Tokens spent since the last update feed hunger. Decay is computed on read from elapsed time, so nothing has to tick in the background.
- Growth and evolution. Stages unlock at level milestones (section 7.1). Each stage gets its own sprite sheet.
- Unlockables. Accessories are separate overlay sheets. The base sheet gains per-frame anchor points from Aseprite slices (head, hand), so a hat follows the head. Unlocks go in a new table.
- Multiple pets. More rows in `pet`, each pet with its own layered window. A pet can be tied to one source, such as a Codex monster and a Claude monster, by filtering the ledger on `source`.
- Token reactions. The watcher already sends an update every poll, so a reaction only needs the change since the last one.
- Dollar cost. A per-model price table applied to the ledger.

The ledger keeps raw categories per event, so gameplay can weight them any way it likes, such as cache reads at a tenth, without migrating data.

## 13. Porting notes

- Pet logic, sprites, database, watcher, parsers and proxy port unchanged. The tools keep their logs under the home directory on every OS.
- `tray-icon` already supports the macOS menu bar and Linux (GTK with libappindicator).
- On macOS, the pet is a borderless transparent `NSWindow` at floating level. Click-through means toggling `ignoresMouseEvents` from the alpha under the cursor. Ground is the bottom of `NSScreen.visibleFrame`, which is the top of the Dock. Window bounds come from `CGWindowListCopyWindowInfo`.
- On Linux under X11, the pet uses an ARGB visual with an XShape input region for click-through. Ground comes from `_NET_WORKAREA` and the window list from `_NET_CLIENT_LIST_STACKING`.
- Linux under Wayland is the biggest porting risk. Wayland clients cannot place their own windows at absolute positions or read other windows' positions. `wlr-layer-shell` covers KDE and wlroots compositors, but GNOME doesn't support it. Window walking can't work on Wayland at all. The plan is to run under XWayland where available and fall back to ground-only walking elsewhere.

## 14. Milestones

M0 spikes, timeboxed, before real code:

1. A layered window shows a 64x64 PNG with alpha. Clicks pass through transparent pixels, and opaque pixels receive clicks without taking focus.
2. `tray-icon` works inside a hand-written `GetMessage` loop and survives an explorer.exe restart.
3. Capture real fixture records from Claude Code, Codex CLI and Gemini CLI on this machine. Confirm field names and the normalization in sections 9.4 to 9.6.
4. Check Ollama and LM Studio usage fields in streamed and non-streamed responses.

M0 results (2026-12-09):

1. Done. Alpha-0 pixels pass clicks through and opaque pixels hit the pet window, checked with `WindowFromPoint`.
2. Done. `tray-icon` 0.28 runs inside our own message loop and already re-adds its icon on `TaskbarCreated`.
3. Claude Code checked against real logs. Fields match section 9.4. Subagent sessions sit in subfolders, so the recursive walk is needed. Repeated lines for one response carry identical counts. Codex CLI and Gemini CLI aren't installed on the dev machine, so their formats are still unverified.
4. LM Studio's server logs only hold llama.cpp debug lines (`n_tokens = ...`), not per-request usage, so the proxy plan stands. Ollama isn't installed, so it's still unverified.

Then:

Progress (2026-12-09): M1 to M7 are done, with `config.toml` arriving in M4. On the dev machine the first backfill read 12 GB of Claude Code logs (2863 files, 112k usage events) in about 10 s, peaking at 30 MB RAM, and produced a 32 MB database. Today's totals matched an independent recount of the raw logs exactly. At steady state, polling plus pet animation costs 0.7% of one core, on the taskbar or on a window. A scripted test confirmed the monster lands on a window's visible top edge, walks along it, and falls to the taskbar when the window closes. It also ignored a title bar hidden behind a maximized window. The proxy passes streamed replies through chunk by chunk: a test holds back the upstream's second chunk until the client confirms it received the first. A run against a stand-in Ollama server recorded the right counts in the database. Neither Ollama nor LM Studio was running on the dev machine, so their real reply formats are still unverified. The release build was checked against section 11. The monster is visible 97 ms after launch, and a second launch exits. CPU is 0.57% of one core and memory 18 MB. The exe is 4.1 MB with the C runtime linked statically. Searching the database and log for phrases from real prompts found nothing.

- M1, walker. Pet window, sprite loader with a placeholder sheet, walking and turning on the ground, DPI scale, monitor handling, fullscreen hide, topmost re-assert.
- M2, tray. Icon, menu, show/hide, pause, bring home, quit, autostart, single instance, config file, log file.
- M3, behaviors. Idle state machine, sleeping on user idle, drag and drop, fall, land.
- M4, tokens. SQLite, watcher, three parsers with fixture tests, stats in the tray.
- M5, window walking. Platform detection, landing, walking off edges, the toggle, cost measurement.
- M6, proxy. Ollama and LM Studio routes, the toggle, the uncounted counter.
- M7, art and release. Final sprite sheet, icons, version info, a README covering Gemini telemetry and proxy setup, and a release build checked against section 11.

## 15. MVP acceptance checklist

- [x] Launching the exe shows the tray icon, and the monster drops onto the taskbar within 1 s. No taskbar button, no Alt+Tab entry, focus stays where it was. (97 ms; window styles checked.)
- [x] The monster walks, turns at monitor edges, stands, sits, looks around, falls asleep after 5 min without user input and wakes on input. (Walking and sitting seen live; sleep and wake covered by a unit test.)
- [x] A click on empty space inside the monster's rectangle reaches the window underneath. (Checked with `WindowFromPoint`.)
- [ ] Dragging the monster to another monitor and dropping it: it falls, lands and keeps walking on that monitor.
- [ ] Dropped above a window, the monster lands on the title bar. It falls when it walks off the end, and when the window is minimized, closed or moved vertically. (Landing and falling on close checked live; walking off the end by a unit test; minimizing and moving not yet.)
- [ ] The monster is the right size at 100%, 150% and 200% scaling, including after dragging it between monitors with different scaling. (150% checked.)
- [ ] The monster hides during a fullscreen game, video or presentation and comes back after.
- [x] The tray shows today, last 7 days and all-time totals per tool, plus top models. Claude Code's daily total matches `ccusage` for the same day. (Matched an independent recount of the raw logs instead of `ccusage`.)
- [ ] A Codex CLI or Gemini CLI turn shows up in the tray within 10 s.
- [ ] With the proxy on, streamed and non-streamed Ollama and LM Studio requests get recorded, and the clients behave the same as when connected directly. (Checked against stand-in servers only.)
- [x] Searching the database and the log for a known prompt string finds nothing.
- [ ] The autostart toggle works and still works after moving the exe.
- [ ] After killing explorer.exe, the tray icon returns.
- [ ] Over one hour, average CPU stays under 1% and memory under 40 MB. (30 s samples: 0.57%, 18 MB.)

## 16. Risks

| Risk | Mitigation |
|---|---|
| A tool changes its log format without notice | Fixture tests per parser. Bad records are skipped and counted, never fatal. `Unreadable log records` shows in stats |
| Claude Code writes several lines per response | Dedupe key plus max-upsert |
| Other topmost windows or the taskbar cover the monster | Topmost re-assert every 2 s. The monster stands on the taskbar's edge, not over its buttons |
| Odd windows (custom title bars, overlays, invisible borders) make window walking look wrong | Extended frame bounds, cloaked filter, visibility test, minimum size, tray toggle to turn it off |
| The proxy slows streaming | Chunks pass straight through, never buffered. Off by default |
| Wayland | Section 13 |
| Antivirus flags an unsigned exe that reads other apps' files and opens ports | Proxy off by default. Code signing after the MVP |

## 17. Open questions

- The monster's name, and whether users can rename it. `pet.name` exists either way.
- Should right-clicking the monster open the tray menu?
- Throwing, so the monster keeps horizontal momentum on release.
- Should the monster ride along when its window moves sideways?
- Does a real stats window come later, or do stats stay in the tray?
- How gameplay weights token categories, such as whether cache reads count in full. The ledger keeps raw counts, so this can wait.
