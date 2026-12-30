# AdiStudio

Lightweight native Rust live studio for Windows 10/11 x64, built for
low-spec laptops. UI, compositor, recording and streaming are native Rust (egui/eframe),
no Electron. One explicit tradeoff: Browser Source renders JS widgets
with the system Microsoft Edge in an isolated module (see below).

![AdiStudio main window](docs/screenshots/main.png)

## Features

- **Scenes & sources** — multiple scenes, Landscape 16:9 (1280×720) and
  Portrait 9:16 (720×1280) canvas, drag/resize/layer/lock/show-hide,
  crop, flip, fit/fill/stretch/center, brightness/contrast/saturation/
  opacity filters, Studio Mode with Preview/Program and Cut/Fade
  transitions.
- **Capture** — Display, Window and Game Capture via Windows Graphics
  Capture, camera via Media Foundation, color/text/image and image
  slideshow sources. Double Layout previews landscape + portrait side
  by side; output uses the selected orientation.
- **Audio mixer** — microphone (WASAPI) and desktop audio (WASAPI
  loopback) with live VU metering, per-channel gain and mute that
  affect the recorded/streamed mix, plus a 4-pad WAV soundboard mixed
  into the output.
- **Recording** — MP4 (H.264 + AAC) with duration indicator, saved to a
  folder you choose.
- **Streaming** — RTMP/RTMPS publish with the Server URL and stream key
  from your platform's official encoder settings. Live bitrate,
  dropped-frame and duration status. **Pause LIVE (local)** mutes audio
  and shows a pause screen without disconnecting.
- **Live Feed panel** — chat, gifts, follows, likes and viewer counts
  from your own LIVE, All/Chat/Gifts/Activity filter, chat input
  ("Say something..."), Alert Box overlay in the program output with
  per-event alert sounds and custom CSS, Viewer Wishes, TTS with
  blocked-users list, plus stream health and a pop-out window
  (always-on-top pin, opacity, click-through, pinned join bar).
- **Extension Hub + Camera & Devices (1.0.7)** — top quick bar
  (Camera & Devices, Audio, LIVE Widgets, Remote, Extension Hub,
  Tutorial, Docs); Extension Hub shows real component status
  (bundled scrcpy, cameras, Face AR model, browser engine, plugins,
  AirPlay receiver/Bonjour, virtual camera); Camera & Devices lists
  cameras/capture cards and opens five separate phone popups:
  Android USB, Android Wi-Fi, Direct USB Webcam (Android 14+,
  lens/rotation/phone mic), iPhone USB (CoreDevice capture, iOS 17.4+,
  Developer Mode, Trust pairing, HEVC decode; Mobile Cast RTMP
  alternative), iPhone AirPlay (Bonjour check +
  Disconnect). LIVE Diagnostics keeps 20 recent samples + 360
  minute snapshots (CPU/GPU shown as "-" when unread, never fake
  0%) and includes them in the Self-Test report export.
- **Exactness (1.0.8)** — menu bar File/Edit/View/Docks/Tools/Help,
  detached Studio Preview window (Program/Preview, F11 fullscreen),
  floating top-right host notices, bilingual ID/EN dialog bodies.
- **Compact + motion (1.0.9)** — tighter, aligned, neat UI at
  reference density; subtle hover/press transitions and slide/fade
  host notices, restrained and low-spec friendly. Settings labels
  fully bilingual. QR login survives platform rate-limiting
  (error_code 7) with honest status; Login Otomatis dari Browser
  remains the main sign-in path.
- **Sign In / Account / Manage Broadcast / Boost** — Login Otomatis
  dari Browser (imports your own TikTok session from your own
  Edge/Chrome/Brave/Firefox profile on this PC after explicit
  consent; account shown for confirmation; cookies never logged),
  QR login with auto-poll/auto-refresh and Indonesian step-by-step
  guidance, or manual cookie paste, for your own account, broadcast
  title/category/topic, create LIVE room to fill Server URL + stream
  key, mid-live title update attempt (room/update_room, unverified
  until tested on your own LIVE), official LIVE Goal
  create/pin/cancel/refresh (Extras), and real Boost status.
  Promote / Viewer Wishes / Co-host / Multi-Guest / LIVE Goal
  panels can also be opened in your own running official LIVE
  Studio via its localhost Stream Deck channel (Extras), so
  eligibility/payment/guest choice stay in the official app.
  Unofficial connection: see warning. No request signer is used:
  AdiStudio does not forge X-Bogus/X-Gnarly signatures and never
  sends your session to a third-party signer; read paths run
  unsigned with only your own session msToken, and
  signing-protected writes may be refused honestly.
- **Dual output** — encode landscape + portrait simultaneously
  (dual recording files and optional second stream URL), plus Double
  Layout preview.
- **Media / Mobile Cast / Browser sources** — H.264+AAC MP4 media
  source with play/pause/loop/seek and audio in the mix; Mobile Cast
  local RTMP ingest from your phone; Browser Source URL rendered by
  system Edge (tradeoff stated in-app). Source groups, nested scenes,
  chroma key and .cube LUT filters.
- **Per-app audio** (Windows 11 WASAPI process loopback) and
  **Virtual Camera** (Windows 11, installer-registered COM DLL).
- **Profile** — scenes/sources/settings saved as JSON under
  `%APPDATA%\AdiStudio\profile.json`, with export/import.
- **Hardware probe** — displays, windows, cameras, audio devices and an
  encoder self-test in Settings → About.
- **1.0.2 extras** — Face AR (built-in detection: Glow/Glasses/
  Sticker/Elongate), pro-audio expert chain (gate/EQ/compressor/
  limiter) + sidechain ducking, native ReaStream DAW UDP receiver (UDP 58710, identifier-matched, planar f32),
  Web Remote/API (token QR, phone browser), local sandboxed Plugins
  with example clock overlay, Replay Buffer, Auto-Scene Switcher,
  multi-track MKV recording (mix/mic/desktop/extras), MP4/MKV/FLV
  recording, TTS (Windows SAPI), pin comment + viewer list, chatbox
  CSS presets (Comic Pop/Royal Gold/Signal HUD) + Counter & Timer
  source, OBS/Streamlabs/.ttls import, scrcpy/AirPlay mobile cast
  launchers, guest RTMP feed, YouTube double stream, Media
  Foundation hardware encoder (NVENC/QSV/AMF) with OpenH264 fallback,
  and browser-source page audio into the mixer.

- **1.0.5 (reference dissection + bug fixes)** — LIVE/chat reconnect
  with backoff + generation guard + heartbeat + fragment reassembly,
  TTS/alert/soundboard truncation bugs fixed, beauty/LUT/slideshow
  pipeline fixes, HTTPS timeouts/caps, dock clipping fixed, adaptive
  repaint. See REFERENCE_DISSECTION.md.
- **1.0.4 (binary-audit backlog)** — full English/Bahasa Indonesia UI
  (menus, docks, 9 Settings tabs, Welcome/Tutorial; language + UI
  scale in Settings → General and Welcome, persisted), Memory Guard
  (RAM/process monitoring, Low Power preview cap 10 FPS, Eco preview
  pause; output never degraded), bindable hotkeys for 24 actions
  (click-to-bind, Clear, Reset) + undo/redo, Web Remote expanded to
  12 actions, auto-adapt preset step-down when frames drop,
  Auto-Trim black borders, capture-card detection with HDMI audio
  hint, broadcast-loudness auto makeup gain, system UI font picker,
  verified in-app updater (installer only launches after SHA256
  matches the release SHA256SUMS.txt; skip-version supported),
  portable zip + SHA256SUMS + PROVENANCE.md per release, and
  `--bench-encode` for honest encode/RSS measurement.

## Streaming to TikTok (or anywhere)

AdiStudio streams like OBS: it needs a **Server URL + stream key** from
the platform. Whether your account gets one depends on the platform's
LIVE eligibility for your account and region — AdiStudio cannot grant
LIVE access or bypass eligibility/payment. Sign in with your own
account (QR or browser session) and use Manage Broadcast, or paste the
Server URL and key in Settings → Stream, then **Start Streaming**. The
stream key is kept in memory for the session only: never saved to disk,
never logged. The Setup component **TikTok LIVE core engine
(AdiStudio native)** installs `AdiStudio-LiveCore.exe`, AdiStudio's own
clean-room engine helper that probes the push host before Go LIVE
(Manage Broadcast -> Check core engine); it is never ByteDance's
proprietary MediaSDK. Unchecking it keeps every LIVE method working. Session cookies stay on your PC in Windows protected
storage; Log Out deletes them.

> **Unofficial-client warning:** Sign In, Live Feed, Manage Broadcast
> and Boost use unofficial endpoints for your own account, logged in
> by yourself. The platform may restrict unofficial clients or
> accounts. AdiStudio never claims this is safe. Use at your own risk.

AdiStudio is independent software. It is not affiliated with TikTok,
ByteDance, or any streaming platform.

## Install

Download `AdiStudio-Setup.exe` from Releases and run it. It installs
per-user (no admin) to `%LOCALAPPDATA%\Programs\AdiStudio` with Desktop
and Start Menu shortcuts. The installer is unsigned, so Windows
SmartScreen may warn on first run; verify the SHA256 from the release
notes if you want to be sure.

Recommended for low-spec laptops: 720p30, video bitrate 2500–4500 kbps.

## Build from source

```powershell
cargo build --release
```

Windows installer (NSIS):

```powershell
makensis packaging\windows\installer.nsi
```

Audit/test modes (same engine as the UI):

```text
AdiStudio --probe
AdiStudio --capture-test capture.png
AdiStudio --record-test test.mp4 --seconds 6
AdiStudio --stream-test rtmp://127.0.0.1:1935/live testkey --seconds 6
```

## Changelog

See [CHANGELOG.md](CHANGELOG.md). Audit/research notes live in [docs/](docs/).

## License

MIT. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
H.264 encoding uses OpenH264 (BSD-2-Clause, Cisco); AAC encoding uses
soundkit-aac (MIT). Note that codec patent licensing is separate from
these copyright licenses.
