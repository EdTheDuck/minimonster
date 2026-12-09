# MiniMonster

A desktop pet for Windows. A small fuzzy monster walks along your taskbar, naps when you step away, and can be picked up and dropped onto other windows. It lives in the system tray and has no main window.

It also keeps count of the tokens your AI tools use (Claude Code, Codex CLI, Gemini CLI, and local models through Ollama or LM Studio). For now it only records and shows those counts; later versions will turn them into things for the monster to do.

![The monster idling, walking, looking around, yawning, sleeping and being carried](docs/preview.png)

The design and plans are in [docs/design_doc.md](docs/design_doc.md).

## Running it

Needs Windows 10 or 11.

Double-click `build.bat`, or run it from a terminal. It builds `target\release\minimonster.exe`, which you then run. Quit MiniMonster from the tray before rebuilding, since a running copy locks the exe. The same build by hand:

```
cargo build --release
```

The build needs Rust (stable) and the Windows SDK, which comes with the Visual Studio C++ build tools. The SDK's `rc.exe` embeds the icon. The exe is portable: copy it anywhere and run it. Starting it a second time does nothing, since only one copy runs at a time.

## Using it

- **Drag** the monster with the left mouse button and let go. It falls onto whatever is below: the taskbar or a window's title bar. Clicks on the empty space around it go to the window underneath.
- **Double-click** the tray icon to hide or show it.
- **Right-click** the tray icon for the menu:
  - today's token count, per tool, plus a **Stats** submenu with the last 7 days, all time, input/output/cache split and top models
  - Hide pet, Pause, Bring pet home (if it gets lost)
  - Walk on windows, Local model proxy, Start with Windows
  - Open data folder, Quit

The number above its head is its level. It starts at 1 and climbs to 100 as you spend tokens. Cache reads count a tenth, since they're cheap re-reads of the same context. Each level-up sets off 3 seconds of fireworks on the monster's screen. Level 10 takes about a day of heavy Claude Code use, and level 100 about a year; the full curve is in the [design doc](docs/design_doc.md#71-level).

The monster falls asleep after 5 minutes without keyboard or mouse input and wakes up when you come back. It hides while a fullscreen game, video or presentation runs.

## Token tracking

The app only stores counts: tool, model, time, session id and the number of tokens. It never stores prompt or response text. It reads other programs' log files and never changes them.

**Claude Code** and **Codex CLI** work without setup. The app reads their session logs from `%USERPROFILE%\.claude\projects` and `%USERPROFILE%\.codex\sessions`, or from `CLAUDE_CONFIG_DIR` and `CODEX_HOME` if you set those. On first start it reads all existing history in the background.

**Gemini CLI** only writes usage to disk when its telemetry goes to a file. Add this to `%USERPROFILE%\.gemini\settings.json`, using your own user name in the path:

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

`logPrompts: false` keeps your prompts out of that file.

**Ollama and LM Studio** keep no token log, so the app can count them through a proxy on your own machine. Turn on **Local model proxy** in the tray menu, then point your clients at the proxy instead of the server:

| Server | Point clients at | Proxy forwards to |
|---|---|---|
| Ollama | `http://127.0.0.1:11435` (for the `ollama` command: `set OLLAMA_HOST=127.0.0.1:11435`) | `127.0.0.1:11434` |
| LM Studio | `http://127.0.0.1:1235/v1` | `127.0.0.1:1234` |

The proxy only accepts connections from your own PC and passes requests and replies through unchanged. OpenAI-style streaming replies only include token counts if the client asks for them (`stream_options: {"include_usage": true}`); replies without counts are tallied under "Local model replies without counts" in the Stats menu instead of being guessed.

If you'd rather not change your clients, move Ollama itself to another port (for example `OLLAMA_HOST=127.0.0.1:11436` for the server) and give the proxy port 11434 in the config. Clients then lose their connection whenever MiniMonster isn't running.

## Settings and data

Everything lives in `%APPDATA%\MiniMonster` (tray menu: Open data folder):

- `config.toml`: settings, created on first run with comments. Delete it to get the defaults back.
- `minimonster.db`: the token counts (SQLite).
- `minimonster.log`: errors, if any.

```toml
scale = 1                 # screen pixels per art pixel at 100% display scaling
walk_on_windows = true
local_model_proxy = false
poll_secs = 5             # how often the log files are checked

[paths]                   # extra log folders, on top of the defaults
claude_code = []
codex = []
gemini_telemetry = ""

[proxy]
ollama = { listen = 11435, upstream = 11434 }
lmstudio = { listen = 1235, upstream = 1234 }
```

To remove MiniMonster, untick Start with Windows, quit it, then delete the exe and the data folder.

## Art

The monster is a 64x64 sprite sheet in `assets/imp.png`, with frame timings and animation tags in `assets/imp.json`. The game loads both from inside the exe.

- `assets/src/imp.aseprite` is the editable source. After changing it, export with:

  ```
  aseprite -b assets/src/imp.aseprite --sheet assets/imp.png --data assets/imp.json --format json-array --list-tags
  ```

  Keep every frame 64x64 with the feet on the bottom row, and keep the tag names: `walk`, `idle`, `look`, `sit_down`, `sit`, `yawn`, `sleep`, `dragged`, `fall`, `land`. Walk frames face right; the game mirrors them.
- `assets/src/build_imp.py` made the sheet from the six poses in `assets/src/imp_poses.png` (front, both sides, back, sitting, sleeping). Running it again overwrites `imp.png` and `imp.json`, so don't run it after editing in Aseprite.
- `assets/icon.ico` is the tray and exe icon.

## Development

```
cargo test
cargo test platforms_smoke -- --ignored --nocapture   # lists window edges on your real desktop
```
