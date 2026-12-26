# AdiStudio — Audit & Test Evidence (2026-12-25)

No placeholder/dummy features: every control visible in the UI is wired
to a real implementation. Features without a safe/official path
(platform chat/gifts, fake QR login, Boost/Account) are not shown.

## Visual audit vs reference

Reference layout (menu bar File/Edit/View/Scenes/Sources/Tools/Help,
canvas left + Live Feed right, zoom/Scale to Window + resolution/FPS
readout, source toolbar Properties/Filters/X/Y/W/H/Fit/Fill/Stretch/
Center/Flip/Reset, five bottom docks Scenes/Sources/Audio Mixer/Scene
Transitions/Controls, status bar Offline/Target/Drops/Encoder) is
implemented and verified by Wine screenshot
`screenshots/main.png` compared against `VISUAL_AUDIT.md`.
Intentional deviations (honesty over imitation): Live Feed shows real
session events/stream health instead of fake chat; `Sign In` replaced
by `Stream Key` settings; Boost/Account/Double Layout omitted;
Pause LIVE (local) and Refresh Devices are real.

## Function audit

- Capture: Display/Window via Windows Graphics Capture
  (windows-capture), camera via Media Foundation (nokhwa, MJPEG
  decoded in-app). Linux X11 capture proven on server:
  `--capture-test` → `capture ok 1600x1000 nonblank=true`.
  Windows capture runtime only provable on a real Windows laptop.
- Audio: mic via cpal/WASAPI, desktop via WASAPI loopback (render
  device initialized as capture), resampled 48 kHz stereo, mixer
  gain/mute in the actual mix, live peak VU. Mix/gain/mute and
  resampler unit-tested.
- Recording: MP4 H.264 (OpenH264) + AAC-LC (soundkit-aac), own muxer.
  Server test: 6 s record → 32,658 bytes, ffprobe h264 1280×720 +
  aac 48 kHz stereo, duration 6.005 s, full ffmpeg decode OK.
- Streaming: own RTMP/RTMPS publish client (handshake, AMF0
  connect/createStream/publish, AVC/AAC FLV tags, chunking).
  Local MediaMTX v1.23.0 test: server log `is publishing to path
  'live/aditestkey'`, ffprobe of the live stream h264 1280×720 +
  aac 48 kHz stereo, 210 frames encoded, bitrate reported.
  Wrong-address test surfaces `Could not connect … Connection
  refused` in UI/events; stream key never logged or saved.
- Encoder deviation from plan: Media Foundation hardware encoder was
  replaced by OpenH264 + pure-Rust AAC because it is provable on the
  server and cross-builds MSVC static-CRT; MF presence is probed and
  reported. H.264 patent note is in README/THIRD_PARTY_NOTICES.
- Error handling: camera/display/window absence, audio device absence,
  RTMP connect failure and stream disconnect all surface as UI
  notices/events; output keeps running or stops cleanly.
- Licenses: cargo metadata audit, 419 packages all platforms, zero
  copyleft-only licenses; soundkit-aac pinned `owned-lc` (no FDK),
  nokhwa without mozjpeg. No GPL code/assets copied; layout/labels
  observed from public screenshots only.

## Build / installer

- `cargo test`: 8 passed (compose, audio mix/resample, RTMP URL,
  encoder video+audio).
- Linux release build OK; MSVC release via cargo-xwin, static CRT,
  PE32+ GUI x64, icon + VERSIONINFO 1.0.0 embedded, imports are
  Windows system DLLs only (incl. mfplat/d3d11/coremessaging).
- Wine: `--probe` on the Windows exe exits 0 (display detected,
  encoder ready, MF present; a coremessaging stub was needed only
  because Wine lacks that Windows DLL). UI demo screenshot captured.
- NSIS per-user installer with logo, shortcuts, uninstaller that
  preserves `%APPDATA%\AdiStudio`.

## Honest limits (only provable on Ximena's laptop/account)

Real Windows Graphics Capture, webcam, WASAPI loopback with real
audio, RAM/CPU on the potato laptop, and an actual TikTok LIVE with
her Server URL/stream key. Server proves recording, RTMP, UI, build
and installer. LIVE eligibility/stream-key availability is decided by
the platform, not AdiStudio.

## Item-by-item audit vs reference (2026-12-25, glyph/double-layout pass)

Reference: `wans-studio/tiktok-studio-rust---by-jiwandev` README/screenshots
plus upstream observations in SPEC.md/VISUAL_AUDIT.md. Status per item:
**SAME** = matches and proven working, **FIXED** = differed and was fixed in
this pass, **BLOCKER** = cannot be made the same safely/officially; not
shown as a fake and not claimed as the same.

### Visual / layout
- SAME: menu bar File/Edit/View/Docks/Scenes/Sources/Tools/Help, scene name
  + Ready/LIVE/REC at right. (Docks menu was missing: FIXED, with Live
  Feed/Studio Mode/Double Layout/Soundboard toggles + Reset Zoom.)
- SAME: canvas left + Live Feed right; zoom -/100%/+, Scale to Window,
  resolution/FPS readout (honest 1280x720 | 30 FPS for low-spec laptops,
  not the reference 1920x1080 | 60 FPS claim).
- SAME: source toolbar Properties/Filters/X/Y/W/H/Fit/Fill/Stretch/Center/
  Flip H/Flip V/Reset when a source is selected.
- SAME: five bottom docks Scenes/Sources/Audio Mixer/Scene Transitions/
  Controls; status bar Offline/Target/Drops/Encoder + Settings/Stream Key.
- FIXED: tofu boxes. All UI strings are now ASCII (grep for non-ASCII in
  app/src returns none), the Live Feed dot is drawn, source rows show the
  plain source name, order buttons read Up/Dn, and DejaVu Sans is embedded
  as a fallback font so user-entered names do not render as boxes.
  Verified by Wine screenshot `screenshots/main.png` (1600x1000): no tofu,
  no overlap, no truncated text.
- SAME: Studio Mode Preview/Program + blue Transition; Add Source dialog
  (type, name, device picker, Make source visible, Cancel/Add); red
  selection outline + square handles + name/size label; dark blue-grey
  palette with blue selection and red LIVE/record accents.
- Deviation: dock icons are clear text labels (Eye/Open, Up/Dn, Props)
  instead of pictograms, so nothing renders as tofu.

### Function / features
- SAME: scenes landscape/portrait, add/duplicate/rename/delete, reorder,
  Import (FIXED: Import button added to the Scenes dock), profile
  export/import JSON, hotkeys Ctrl+1-9/R/Shift+L/P/D/Delete.
- FIXED: Double Layout button now previews the same scene in landscape and
  portrait side by side (screenshot `screenshots/double-layout.png`,
  click-tested in Wine). BLOCKER part: simultaneous dual-orientation
  output encoding is not implemented; output stays the selected
  orientation. Not claimed as dual output.
- SAME: sources show/hide, lock, reorder, properties, filters
  (brightness/contrast/saturation/opacity), crop, flip, fit/fill/stretch/
  center, drag/resize on canvas.
- FIXED: Game Capture source (window capture of the chosen game window via
  Windows Graphics Capture) and Image Slideshow source (folder of
  PNG/JPEG advancing every 5 s) added to Add Source/Properties.
- SAME: Display/Window capture, camera, color/text/image sources.
- SAME: audio mixer Desktop + Mic/Aux, segmented VU, dB readout, fader,
  mute in the real mix. FIXED: 4-pad WAV soundboard (Tools/Docks >
  Soundboard) decoded and mixed into recording/stream; unit test
  `soundboard_wav_parse_and_mix` proves parse + mix + stop.
- SAME: transitions Cut/Fade + duration; Controls Start Streaming,
  Manage Broadcast (stream settings), Pause LIVE (local), Start
  Recording, Studio Mode, Settings, Refresh Devices.
- FIXED: Live Feed Pop out opens an always-on-top window with the same
  real stats/events (click-tested in Wine).
- SAME (previous evidence): MP4 recording, RTMP/RTMPS publish, error
  surfacing, hardware probe, settings tabs General/Stream/Output/Audio/
  Video/Hotkeys/About.
- Tests/build this pass: `cargo test` 9 passed; MSVC release build via
  cargo-xwin with static CRT (no VCRUNTIME/MSVCP imports); NSIS installer
  rebuilt, 4,362,731 bytes, SHA256
  9818c3a93236195c740314bc9cad62c23770ec0f062d1962e4d34e430f1274ee.

### BLOCKER / honest deviations (not the same, not faked)
- Live Feed chat, gifts, follows, likes, viewer counts, chat input,
  Alert Box, Viewer Wishes: no official public TikTok API exists for
  realtime LIVE chat/gifts; unofficial reverse-engineered paths risk the
  account. AdiStudio shows real session events/stream health instead.
  Option: keep the official platform panel open beside AdiStudio.
- Sign In / QR login / browser login / switch account / Boost / Account:
  private platform protocol and LIVE eligibility; emulating it risks the
  account. AdiStudio uses the official Server URL + stream key only.
- Manage Broadcast title/category/topic/promotion checks: platform-side
  metadata, not settable over RTMP; the button opens stream settings.
- Not implemented and not shown: browser source, mobile cast, media
  (video file) source, virtual camera output, per-app audio capture,
  source groups/nested scenes, chroma key/LUT filters, dual simultaneous
  output. Each needs its own real implementation; none is stubbed in UI.
- Encoder is OpenH264 software + pure-Rust AAC (provable on server,
  static-CRT MSVC), not Media Foundation hardware encoding.

Conclusion: visual layout, controls and core studio functions match the
reference workspace as far as they can be built real in native Rust;
the BLOCKER items above mean AdiStudio is **not** claimed to be an exact
copy ("sama persis") of the reference. Publishing must not claim otherwise.

## Phase: unofficial-lawful + remaining blockers (2026-12-25)

Ximena's decision: "gapapa unofficial juga yang penting bukan hal
ilegal, gas aja samakan persis semuanya". Implemented for her OWN
account only, logged in by herself; no eligibility/paywall bypass, no
credential harvesting, no other people's private data, no copied
code/assets. ToS/account-restriction risk is shown in UI/README and
never claimed safe. Session stored only locally (Windows DPAPI),
never logged, logout deletes it.

### SAME/FIXED with server evidence
- Dual simultaneous output: engine encodes landscape+portrait at the
  same time. `--record-test dual.mp4 --dual --seconds 5` produced
  dual-landscape.mp4 (h264 1280x720 + aac 48k stereo, 4.99s) and
  dual-portrait.mp4 (h264 720x1280 + aac, 4.96s); both full ffmpeg
  decode OK. Dual streaming uses a second Server URL when set.
- Media source: own MP4 demuxer + OpenH264/AAC-LC decode, play/pause/
  loop/seek/volume, audio into mix. `--media-test` on an ffmpeg-made
  640x360 H.264+AAC file: nonblank frame, position 2.49/6.04s,
  audio_peak 0.125 into mixer channel, seek to 0.5s landed ~1.08s.
  Missing file surfaces honest error. Format limit stated in UI:
  H.264+AAC MP4/MOV.
- Chroma key + .cube LUT in compose; unit test
  `chroma_key_and_lut_pixels` (green keyed out revealing background,
  identity LUT sample).
- Source groups + nested scenes in model/UI/compose; unit test
  `group_and_nested_scene_render`.
- Mobile Cast: local RTMP ingest server (standard RTMP, phone
  publishes to rtmp://<pc-ip>:1935/live/cast). `--ingest-test 11935`
  published H.264+AAC into the ingest: frame 640x360 nonblank,
  audio_peak 0.400 in mix.
- Dock icons: self-drawn painter pictograms (eye/eye-off, lock/
  unlock, plus, trash, gear, up/down), no icon font/copied assets.
  Wine screenshot `screenshots/main.png` inspected: no tofu/overlap.
- Platform UI wired to real unofficial endpoints (own account):
  Sign In QR + browser-session paste, Account/switch/logout,
  Manage Broadcast title/category/topic + create LIVE room filling
  Server URL/key, Boost real status check, Live Feed chat/gift/
  follow/like/viewer counts via webcast websocket + protobuf decode,
  chat input send, Alert Box overlay drawn into program output,
  Viewer Wishes list from real chat. Honest errors when session
  expired / not eligible / protocol changed; no fake data.
- Per-app audio: WASAPI process loopback via wasapi crate
  `new_application_loopback_client(pid, include_tree)`, process
  picker in Settings > Audio. MSVC compile-verified; runtime needs
  Windows 11 laptop.
- Virtual camera: official Windows 11 path. Host calls
  MFCreateVirtualCamera (dynamically loaded so Windows 10 still
  starts the app); COM media-source DLL in `vcam/` (IMFActivate ->
  IMFMediaSource/IMFMediaStream, RGB32 1280x720 samples from the
  app's frame file), DllRegisterServer writes HKLM CLSID, installer
  registers with admin approval. DLL MSVC build OK (253,440 bytes).
- Browser Source explicit tradeoff: JS widgets need a browser
  engine, so the isolated source renders URL with system Microsoft
  Edge headless; UI/core stays native Rust, no Electron/WebView.
  Refresh by re-render; stated in Properties/UI/audit, not hidden.
- Regression: `cargo test` 14 passed; Linux capture test
  `capture ok 1600x1000 nonblank=true`; MSVC static-CRT build OK, no
  mfsensorgroup/VCRUNTIME/MSVCP imports; NSIS installer rebuilt
  4,708,489 bytes, SHA256
  071bc736a449db1799d43c7ae053683f4e2ccaded2cbdbd243dbe57fd8570462.

### Only provable on Ximena's laptop/account (not claimed passed)
1. QR scan with her phone + browser-session sign-in on her account.
2. Create LIVE room eligibility + real Server URL/key grant.
3. Real LIVE: chat/gifts/follows/likes/viewers arriving, chat send,
   Alert Box on real gift, Boost status for her account.
4. Per-app audio capture of a real app (Windows 11 WASAPI loopback).
5. Virtual camera appearing in Windows Camera/Chrome/Zoom after
   installer admin registration (Windows 11).
6. Browser Source rendering a real alert widget URL in Edge.
7. Mobile cast from her phone on same Wi-Fi.
8. Windows Graphics Capture/camera/WASAPI/RAM-CPU on laptop kentang.
Protocol endpoints may change; failures surface as honest errors.

### Research corrections (license/protocol audit)
- TikTok-Live-Connector/TikTokLive are (modified) AGPL and delegate
  signing to Euler Stream; no code was copied from them. AdiStudio's
  transport/protobuf handling is own Rust from public wire-format facts.
- Chat send posts directly to webcast.tiktok.com/webcast/room/chat/;
  the session cookie is never sent to a third-party sign/chat service.
- QR poll uses web-va.tiktok.com check_qrconnect with passport CSRF
  header when present.
- Known hard limits from research: room/create may require request
  signing and LIVE-Studio stream metadata on eligible accounts;
  without a clean local signer AdiStudio surfaces the platform
  refusal instead of faking success or sending the session to a
  paid third-party signer. Boost/Promote purchase is a paid in-app
  product (18+, follower minimum); AdiStudio shows real status and
  links to official Promote, it does not automate payment. Viewer
  Wishes is a local overlay/count from real gift/chat events, not
  the official viewer gift bar. Mid-live metadata edit endpoint is
  not publicly documented; update attempts surface honest errors.

## 100% gap-closing phase (2026-12-25, v1.0.1)

Method: REFERENCE_INVENTORY.md (90 inventory rows, ~180 sub-features
from wans-studio v1.6.8 + upstream tiktok-studio-lite) is the checklist.
Open-source GitHub material was used only as lawful support, licenses
checked per item (see inventory table; AGPL/GPL code not copied).

Closed/proven on server this phase:
- Output presets 720p30 (default) / 720p60 / 1080p30 / 1080p60 both
  orientations, dual output same class, Settings Video radio +
  load warning, readout follows preset. Unit test records 1080p60 MP4
  (1920x1080, 120 frames, ffprobe 60/1). Live CLI record at 1080p60 on
  this 1.5-CPU server encoded 21 frames with 142 dropped in 3 s:
  dimensions correct, realtime 60 FPS software encode NOT proven here
  or on the potato laptop. Reference uses hardware/MediaSDK encode.
- Browser Source realtime CDP screencast (Edge/Chrome headless,
  transparent, resize/reload/navigate/CSS, fps cap). Server test with
  Chrome headless-shell: 640x360 ~19.5 fps, 720p full-screen animation
  ~4.3 fps software-rendered. Page audio not captured.
- Media: native MP4/MOV/MKV/WebM/AVI/WAV demux, H.264/AAC/PCM decode
  proven; Windows Media Foundation backend for HEVC/VP9/AV1/MP3 etc.
  compile-checked only, never run yet. OpenH264 does not output
  B-frames; Windows prefers MF for B-frame files.
- Boost: plan validation + typed confirmation + official Promote web
  handoff (no payment automation, no session sent). Purchase itself
  happens on TikTok surface; eligibility 18+/1000 followers.
- Viewer Wishes: local standings from real gift_id/count/diamond
  events, labelled local; no public endpoint publishes official
  viewer gift bar.
- Signing: clean-room parts only (msToken/verifyFp, web params, honest
  signing-error classification). X-Bogus/X-Gnarly ports are
  deobfuscation-derived; not copied, session never sent to a signer.
  Signing-protected endpoints may refuse; refusal is surfaced.
- Manage Broadcast metadata validated to official limits (title 32,
  intro 150) + best-effort room/update; acceptance only provable on
  Ximena's account.
- Transitions Cut/Fade/Slide/Swipe/Fade to Color; filters Sharpen,
  Rounded Corners, Border, Face Beauty smooth/brighten/warmth;
  Soundboard 12 pads; source search; scene templates; Welcome
  language/UI-scale; Tutorial; Goody Bag (local); LIVE Summary;
  Settings Adaptive + Updates tabs (9 tabs like reference).
- cargo test: 35 passed, 3 ignored (browser/media integration tests
  documented in BROWSER_MEDIA_GAP.md).

Still ADA TAPI BEDA / not 100% (honest):
Boost purchase not in-app; Viewer Wishes not official gift bar;
signing-protected endpoints may refuse; browser page audio missing;
1080p60 realtime encode unproven on low-spec hardware; MF media
backend unrun; plus inventory items not yet implemented (Face AR,
ReaStream, Web Remote/API, plugins, replay buffer, auto-scene,
multi-track, pro-audio expert chain, ducking, TTS, pin comment,
viewer list, CSS presets, chatbox/counter sources, OBS/Streamlabs
import formats, MKV/FLV recording, scrcpy/AirPlay mobile cast,
multi-guest, YouTube double stream, hardware encoder).
Only provable on Ximena's laptop/account: QR sign-in, room create,
real LIVE chat/gift/boost, per-app audio, virtual camera, Edge
browser widget, mobile cast, WGC/camera/WASAPI, RAM/CPU.
Conclusion: closer, but NOT 100% exact. Do not claim otherwise.

## 100% phase 1.0.2 (2026-12-25)

Method unchanged: REFERENCE_INVENTORY.md is the checklist; supporting
open-source material license-checked per item (RESEARCH_102.md);
unofficial only for Ximena's own account, no eligibility/paywall
bypass, no credential harvesting, session local/protected, never to
third parties. Reference/upstream GPL code/assets observed only,
never copied into AdiStudio's own MIT OR Apache-2.0 code. (Research
note claiming AdiStudio is a GPL derivative is not accepted: no
upstream code was copied; features/screenshots were observed and
reimplemented.)

### PERSIS TERBUKTI (server)
- Web Remote/API: token-protected local HTTP server + phone page;
  unauthorized=401, state + scene action proven by real HTTP test.
- Plugins: local `plugins/*/plugin.json` scan, sandbox (relative
  entry, no `..`, no .dll/.exe), example clock overlay installs and
  renders via isolated Browser Source engine.
- Replay buffer: circular encoded buffer, Save Replay writes MP4;
  CLI test clip 2.31 s, ffprobe H.264 1280x720 + AAC, full decode OK.
- Auto-scene switcher: window-title rules logic tested; Windows
  foreground-title hook compile-checked (MSVC), runtime laptop-only.
- Multi-track recording: MKV with mix+mic+desktop+extras AAC tracks;
  ffprobe 1 video + 4 audio, full decode OK. MP4/FLV carry mix only
  (container limit stated in UI/docs).
- Record MKV/FLV: own muxers; ffprobe H.264+AAC, full decode OK.
- Import OBS/Streamlabs/.ttls: own parsers + scene/source mapping,
  sample-file unit tests for all three formats.
- YouTube double stream: second RTMP output; local test both
  listeners received identical H.264+AAC (33,511 bytes each).
- Pro-audio expert + ducking: gain/gate/3-band EQ/compressor/
  limiter chain + sidechain ducking in the real mix path; level
  tests (limiter ceiling, gain reduction, duck depth, gate).
- Pin comment + viewer list: from real Live Feed events (local pin,
  recent-viewer roster capped 20), shown in Extras + chatbox source.
- CSS presets (Default/Comic Pop/Royal Gold/Signal HUD) + Chatbox
  and Counter & Timer sources rendered from real event snapshot.
- Face AR: built-in detection (no model download; rustface BSD-2 /
  YuNet MIT / MediaPipe Apache-2.0 reviewed, none bundled for the
  potato-laptop budget) + Glow/Glasses/Sticker/Elongate following
  the face; synthetic-face unit test. Accuracy below ML models:
  front-facing, good light (stated in UI).
- Guest feed: RTMP ingest source (port 1936); ingest test
  640x360 nonblank, audio_peak=0.400.
- TTS: Windows SAPI via PowerShell (text via file, into mix);
  server has no SAPI/espeak so synth returns honest error there
  (unit test asserts honest-unavailable, never fake audio).

### ADA TAPI BEDA (honest differences, evidence in RESEARCH_102.md)
- ReaStream: Cockos packet format/port not publicly documented, no
  open-source receiver, ReaPlugs proprietary freeware. AdiStudio
  ships an own ReaStream-style UDP receiver (identifier + float
  PCM, loopback-tested into mixer) and states the limit in-app;
  true DAW compatibility unproven. VST hosting of the official
  user-installed plugin is the lawful exact path (not shipped).
- scrcpy/AirPlay: scrcpy Apache-2.0 launched if user-installed
  (window-capture path; not bundled yet, NOTICE/FFmpeg/SDL license
  check required before bundling). AirPlay receivers UxPlay/RPiPlay
  are GPL-3.0: never bundled/linked, launched only if user
  installed. iPhone USB proprietary: honest error, use AirPlay/RTMP.
- Multi-guest platform co-host: no verified lawful invite/permit
  endpoint; third-party cohost services rejected (session to third
  party). Guest RTMP feed is real; platform invite is not faked.
- Boost/Promote: official web handoff only; native in-app purchase
  has no lawful desktop endpoint (18+/1000-follower eligibility
  stays with the platform).
- Viewer Wishes: local standings from real gift events; official
  viewer gift bar has no public start/sync endpoint.
- Signing: PirateTok live-rs 0BSD verified for read-path events
  without signer; X-Bogus/X-Gnarly ports are deobfuscation-derived
  and not copied; session never sent to a signer. Signing-protected
  write endpoints may refuse; refusal surfaced honestly.
- Mid-live metadata: only room/create + room/info documented;
  update attempts surface honest errors.
- Browser page audio: media-element captureStream -> CDP binding ->
  mixer channel; server proof with Chrome headless-shell over
  same-origin HTTP: packets=90, peak=0.125 in 8 s. Cross-origin
  media (incl. file://) is blocked by the browser itself
  (SecurityError surfaced in debug); WebAudio-only graphs may not
  capture.
- Hardware encoder: Media Foundation hardware MFT (NVENC/QSV/AMF)
  with OpenH264 fallback + Settings preference; MSVC compile is
  the server proof, real GPU encode is laptop-only. 1080p60
  realtime therefore still unproven on Ximena's laptop.
- MF media backend: compile-checked; runtime proof laptop-only
  (Wine has no real MF codecs for HEVC/VP9/AV1).

### HANYA LAPTOP-AKUN (not yet verified)
Install/RAM/CPU on laptop kentang; WGC display/window/game, webcam/
capture card, WASAPI mic/desktop/per-app; QR/browser login + account
switch; Manage Broadcast room/eligibility/metadata; real LIVE
chat/gift/follow/like/viewer/chat-send/alert/wishes/pin/goody/
highlight/boost; Pause LIVE live; Dual LIVE + YouTube double with
real keys; mobile cast scrcpy/AirPlay with real phone; virtual
camera in other apps; browser widget audio; hardware encoder +
1080p60 realtime; TTS SAPI voice; long-session stability.

### Conclusion 1.0.2
Inventory items previously missing are now implemented and
server-tested where lawful/possible; remaining differences above
are documented with evidence, and laptop/account verification has
NOT passed yet. Bar 100% is therefore NOT reached and must not be
claimed or notified as 100%.

## 100% phase 1.0.3 (2026-12-25)

Method unchanged: REFERENCE_INVENTORY.md checklist, supporting
GitHub material license-checked (RESEARCH_103_*.md), unofficial
only for Ximena's own account, no eligibility/paywall bypass,
session local/protected, never to third parties, GPL/AGPL code
observed only, never copied/bundled into AdiStudio MIT/Apache.

### PERSIS TERBUKTI (server)
- Self-Test / Diagnostics (Tools + `--self-test` CLI): hardware
  checklist (display/window/camera/mic/desktop/per-app, hardware
  encoder probe, virtual camera, 1080p60 encode benchmark,
  RAM/CPU, record folder, browser engine, scrcpy, TTS) plus
  account/LIVE manual checklist with tick boxes and text report
  export. Report never contains session/stream key (redaction
  unit-tested). LAPTOP_TEST.md gives Ximena the exact one-pass
  laptop/account test and report-back steps.
- Browser Source WebAudio-only audio: pre-load CDP hook taps any
  node connected to AudioContext.destination (oscillator/buffer/
  worklet graphs), not just media elements. Server proof with
  Chrome headless-shell + local WebAudio oscillator page:
  packets=50, peak=0.250 into the mixer channel. Cross-origin
  media elements remain blocked by the browser itself.
- TTS fallback voice: own formant synthesizer (no engine/download)
  when Windows SAPI / espeak-ng is unavailable; unit test peak
  > 0.05 through the real WAV/mix path. Robotic, stated honestly;
  SAPI remains the primary Windows voice.
- scrcpy bundled lawful: official scrcpy v5.2 win64 zip pinned
  (SHA256 f5f70ed1... verified against official SHA256SUMS),
  unmodified subprocess in `scrcpy/` folder with full notice pack
  (Apache-2.0 scrcpy/adb + platform-tools NOTICE, LGPL-2.1 text
  for FFmpeg 9.1/libusb DLLs, zlib SDL, BSD-2 dav1d). FFmpeg build
  verified LGPL (not GPL/nonfree) from the binary's own strings;
  no GPL/AGPL bundled. Wine proof: `scrcpy.exe --version` exit 0,
  SDL 3.4.22, libavcodec 63.24.100. Installer grows ~11 MiB
  (reference bundles scrcpy too). AirPlay GPL receivers still
  never bundled, launcher-only if user-installed.
- ReaStream official VST host: isolated AdiStudio-VstHost helper
  loads the user's own installed reastream-standalone.dll (VST2,
  ReaPlugs; AdiStudio bundles no Cockos/Steinberg code/binaries),
  opens the plug-in editor, streams processReplacing output as
  float32 stereo PCM into the ReaStream mixer channel; plug-in
  crash cannot take the LIVE down. Server proof with own VST2
  sine test plug-in under Wine: PCM 614,400 bytes/2 s, peak 0.300.
  Editor window + real ReaStream identifier/receive flow still
  need Ximena's laptop (Wine here has no display).
- Media Foundation diagnostics: hardware encoder probe shown in
  Settings > Output with selected encoder; transform logic
  (pack_u32_pair, sequence-header SPS/PPS parse, vendor naming,
  encoder choice) hoisted and unit-tested on server.
- Face AR ML: YuNet 2026may model bundled (MIT, 229,738 bytes,
  SHA256 ebafce4e... verified) + tract 0.23.12 pure-Rust inference
  (MIT OR Apache-2.0), letterbox 320, BGR, 5-point landmarks into
  FaceBox, conf>=0.85, NMS, throttled every 3rd frame, classical
  detector fallback. Server proof: unit test on public-domain
  portrait (Emma Albani 1899) finds face conf>=0.85 with
  eyes<nose<mouth landmarks; research spike measured 13.6 ms
  @320x192 / 20.3 ms @320x320 inference and ~28 MB spike RSS on
  this 1.5-core server (RESEARCH_103_FACE.md). Laptop timing/RAM
  and exe-size delta measured at build/laptop test.

### ADA TAPI BEDA (honest, evidence in RESEARCH_103_*.md)
- Boost purchase: still no lawful native desktop endpoint;
  official web handoff only, eligibility stays with platform.
- Viewer Wishes: local standings from real gift events; official
  viewer gift bar start/sync endpoint still does not exist
  publicly (read-only sync confirmed, publish not).
- Signing: read-path works without signer (PirateTok 0BSD
  verified); clean-room signer parts exist but X-Bogus/X-Gnarly
  ports are deobfuscation-derived and not copied; session never
  sent to a third-party signer; protected write endpoints may
  refuse and the refusal is surfaced.
- Multi-guest platform invite: still no verified lawful endpoint;
  guest RTMP feed + read-only co-host state only.
- Mid-live metadata update: still no documented endpoint;
  metadata is set before LIVE, update attempts error honestly.
- ReaStream UDP "style" receiver: packet format still
  undocumented; exact path is the official VST host above.
- Face AR accuracy now ML (YuNet WIDER AP 0.88/0.87/0.75 upstream); user-camera accuracy still laptop-only.
- Hardware encoder / MF media backend / 1080p60 realtime:
  compile + probe proven, real GPU encode laptop-only.

### HANYA LAPTOP-AKUN
Everything in LAPTOP_TEST.md: install/RAM/CPU, WGC/camera/WASAPI/
per-app, QR + account switch, room create/eligibility/metadata,
real LIVE chat/gift/alert/wishes/boost/pause/dual, scrcpy phone
cast + AirPlay, virtual camera in other apps, browser widget,
VST editor + real ReaStream receive, hardware encoder 1080p60,
long session. Self-Test report export is the evidence path.

### Conclusion 1.0.3
More gaps closed and server-proven; remaining differences are
documented with fresh research evidence, and laptop/account
verification has NOT passed yet. Bar 100% is therefore NOT
reached and must not be claimed or notified as 100%.

## 100% phase 1.0.4 (2026-12-25, RESEARCH_104_PLATFORM.md)

Method unchanged: unofficial only for Ximena's own account, no
eligibility/paywall bypass, session local/protected and never to
third parties, clean licenses + notices, no decompiled/AGPL/
unlicensed code copied, nothing published/pushed by this pass.

### Implemented + server-proven
- ReaStream receiver native (replaces the old UDP 58775 "style"
  receiver; official VST host unchanged): UDP 58710, MRSR magic,
  47-byte header (u32 size LE, 32-byte NUL-padded identifier,
  default "default", UI-editable max 31 chars, u8 channels,
  u32 sample rate, u16 sblocklen max 1200), planar f32
  de-interleaved to stereo (mono duplicated, extra channels
  dropped, stated in UI), jitter buffer (40 ms prime, 500 ms cap,
  re-prime after gaps), linear resample to mixer 48 kHz,
  identifier mismatch ignored/counted, MIDI mRSR counted and
  shown (not synthesized), honest bind error (port in use /
  Windows Firewall guidance). Own implementation from spec
  facts (1014.org/Frankel; scythe MIT-OR-Apache and
  dart_reastream MIT checked, notices recorded, no code copied).
  Tests: header/planar/identifier/mono/invalid/MIDI unit tests;
  self-built MRSR datagrams (matching vs mismatched identifier,
  stereo planar, split 1200-sample blocks, 44.1 kHz) through the
  exact receiver path into jitter -> mixer channel -> final mix
  (peak > 0.4, L/R preserved); second-bind error test. Actual
  UDP loopback send is blocked by this server sandbox (EPERM),
  so the socket-level loopback test stays #[ignore]d with that
  reason; real DAW + firewall + drift remain laptop proof.
- LIVE Goal resmi: webcast/goal/commit/ (status=2 active,
  status=4 cancel, max 3 subgoals {id,type,target}, description
  <=80), goal/pin/, goal/get/; payload facts only from
  HadesVks/Projecto-9x (MIT), none of its multi-account/stealth
  behaviour. UI in Extras: description + gift id + target,
  Create/Activate, Refresh, Pin, Cancel, state summary,
  unofficial + risk label, platform refusal (incl. status_code)
  shown verbatim. Unit tests: commit/cancel/pin payloads,
  >3-subgoal local rejection, goal/ongoing_goal parse, refusal
  parse. Without Ximena's account/LIVE this is NOT claimed
  proven live; signing/eligibility/region may refuse.
- Metadata mid-live: title update first path POST
  webcast/room/update_room/ JSON {title, room_id} (fact from
  PedroZamecki/streamerz MIT), verified via room/info on
  success, honest refusal otherwise; category/topic keep the
  previous best-effort path and are labelled as such. Unit
  tests: payload validation (empty/33-char/no-room) + response
  parse. Labelled unverified until tested on her own LIVE.
- LIVE Studio panel handoff via Stream Deck localhost (model
  dannguyen9x/tiktok-live-studio-mcp MIT, protocol facts read
  from its PROTOCOL.md): Windows discovery of the running
  official LIVE Studio process + owned listening ports
  (PowerShell probe), candidate ports owned-first then known
  fallbacks, own WebSocket + Engine.IO/Socket.IO client
  (subprotocol streamdeck_ttls_v1, join_room once,
  action_emit parameterless envelope, result stream_deck/
  <context> code 0/-1) for promote/viewerwishes/co-host/
  multi-guest/livegoal. Code -1 (eligibility/LIVE/panel state)
  and not-running cases surface honest messages; eligibility,
  payment and guest choice stay in the official app. Tests:
  wire encode/decode, envelope, discovery JSON parse, result
  codes, no-Studio error path, and a mock Socket.IO server on
  loopback TCP proving handshake -> join -> action -> result
  (both code 0 and code -1). Real LIVE Studio is laptop proof.
- Signing: no clean-room signer exists and none was added; no
  deobfuscation-derived signer copied, session never sent to a
  third-party signer. Read paths run unsigned; only the user's
  own session msToken/verifyFp are attached, only to TikTok
  hosts. Documented in Extras UI (SIGNING_POSTURE), README and
  THIRD_PARTY_NOTICES.

### Still different / not proven (honest)
Boost purchase native (official web handoff + Promote panel
handoff only), Viewer Wishes official gift-bar publish native
(local standings + panel handoff only), multi-guest invite/
permit native (guest RTMP + panel handoff only), signing-
protected writes may refuse, LIVE Goal + update_room acceptance
on a real account/region, real DAW ReaStream over LAN/firewall,
real LIVE Studio handoff, plus all previous laptop/account
items in LAPTOP_TEST.md. Bar 100% is NOT reached and must not
be claimed or notified as 100%.

## 100% phase 1.0.4 — binary-audit backlog (2026-12-25)

Acuan: binary-audit/BINARY_AUDIT.md §10 + §11 (bedah tahap 2:
26 dialog, 9 tab, ObsProfile 60 field, HotkeyMap 24 aksi, Eco/Low
Power cap 10 FPS, remote API 12 aksi). Referensi terbukti UI Rust +
bridge JS di host Electron TikTok + MediaSDK resmi; AdiStudio tetap
clean-room Rust sendiri, jalur runtime tertutup itu tidak ditiru.
Yang ditandai tidak terbukti di §11.6 tidak dikarang.

### PERSIS TERBUKTI (server)
- Bilingual ID+EN: string table sendiri (80+ kunci, tes kelengkapan
  dua bahasa), istilah disamakan ke referensi (Sunting, Segarkan
  perangkat, Mulai/Akhiri LIVE, Mulai/Stop rekaman, Atur siaran,
  Ekspor/Impor cadangan profil, Widget LIVE, Extension Hub, Kamera
  & Perangkat, Engine dan pembaruan, API kendali jarak jauh, Kelola
  plugin, Diagnostik LIVE). Bahasa + skala UI di Pengaturan Umum
  dan Welcome, tersimpan di profil, Ctrl+0 reset 100%. Font
  antarmuka sistem: ketik nama keluarga, dimuat dari folder font OS,
  tombol Bawaan mengembalikan default; gagal = tetap default.
- Memory Guard: snapshot RAM total/bebas + RSS proses (Linux
  /proc, Windows GlobalMemoryStatusEx + GetProcessMemoryInfo),
  ambang tertulis (Reduced <1.5 GB bebas/<20%/>900 MB RSS, Eco
  <512 MB/<8%/>1.5 GB), Low Power preview cap 10 FPS, Eco preview
  pause, skala preview 1.0/0.66/0.4, budget cache 256/96/32 MB.
  Output tidak pernah diturunkan guard. Readout di status bar,
  Pengaturan Umum, dan Self-Test. Policy unit-tested.
- Hotkey 24 aksi bindable (daftar sama kelasnya dengan HotkeyMap
  referensi): click-to-bind + Clear + Reset di tab Pintasan,
  tersimpan di profil, dispatch nyata untuk semua 24 aksi termasuk
  undo/redo (stack profil 50 langkah), eco mode, counter/timer,
  pop-out lock, soundboard stop-all. Ctrl+1-9 scene tetap.
- Web Remote/API 12 aksi (scene, mic, desktop, record, stream,
  replay, pad, transition, pause, studio, stop pads, counter),
  token wajib, halaman remote diperbarui.
- Auto-adapt nyata: toggle di tab Adaptif; saat stream/record dan
  dropped frames naik >30 dalam 5 detik, preset turun satu tangga
  1080p60->1080p30->720p60->720p30 dengan notice. Bukan teks saja.
- Capture: Auto-Trim black borders (deteksi border near-black,
  crop fractions, unit test letterbox/sidebar + frame penuh/hitam
  tidak di-crop), deteksi capture card (Elgato/AVerMedia/HDMI
  grabber) + hint auto-link audio HDMI di Properties.
- Audio: broadcast loudness auto makeup gain menuju target RMS
  (default -14 dB, clamp +18 dB, limiter tetap), unit test sinyal
  pelan naik ke target dan terbatas.
- Update terverifikasi: tab Pembaruan cek GitHub Releases API,
  banding versi, skip versi tersimpan, unduh Setup + SHA256SUMS,
  SHA-256 implementasi sendiri (test vectors FIPS), installer
  hanya dijalankan bila hash cocok; mismatch ditolak. Portable
  zip + SHA256SUMS + PROVENANCE.md via
  packaging/release/make-release.sh. NOTICE adb diselaraskan
  platform-tools 37.0.4 di semua dokumen.
- Lisensi: cargo metadata 469 paket, nol copyleft-only.
- Pengukuran: --bench-encode (OpenH264 software + RSS). Angka debug
  server 1.5-core: 720p30 5.3 fps, 1080p60 3.0 fps, RSS 45-62 MB —
  debug build, bukan angka rilis/laptop; MF hardware path tetap
  jalur utama di Windows dan hanya terbukti di laptop.

### ADA TAPI BEDA / belum
- Dialog 26 katalog: sebagian besar ada; Extension Hub dan 5 popup
  HP sebagai dialog terpisah belum persis (fitur ada di Ekstra),
  Live Feed settings kaya (filter/suara per event/CSS dock) belum
  selengkap referensi, diagnostik tabel sampel belum.
- Config AdiStudio ±50 field nama kunci sendiri (bukan 60 field
  ObsProfile); orientasi global, bukan portrait_layers per scene.
- Boost in-app purchase, Viewer Wishes gift-bar resmi, multi-guest
  invite, metadata mid-live: tetap handoff/jujur, tidak ada dummy.
- ReaStream UDP kompatibilitas DAW asli belum terbukti; VST host
  resmi pengguna adalah jalur persisnya.

### HANYA LAPTOP-AKUN
Semua LAPTOP_TEST.md + RAM/CPU nyata, MF hardware encode realtime,
WGC/kamera/capture card, WASAPI, QR/login/chat/gift nyata, dual
LIVE, mobile cast fisik, virtual camera, update terverifikasi
end-to-end dari release publik. Bar 100% BELUM tercapai; jangan
klaim/kabari 100% sebelum verifikasi itu ada.

### 1.0.4 tambahan §12 (extract referensi)
- Skema manifest plugin kompatibel kunci referensi
  id/name/version/author/description/kind/entry, implementasi
  sendiri; scanner menerima plugin.json dan manifest.json, sandbox
  entry tetap (relatif, tanpa .., tanpa .dll/.exe). Contoh plugin
  jam ditulis AdiStudio sendiri dengan skema penuh.
- Soundboard 12 pad bawaan disintesis kode AdiStudio sendiri
  (Ding/Pop/Whoosh/Applause/Drum Roll/Buzzer/Victory/Alert/
  Cricket/Rimshot/Sad Trombone/Air Horn, stereo 48 kHz, CC0,
  tanpa sampel pihak ketiga); pad default menunjuk builtin:<nama>,
  pengguna bisa ganti file sendiri. Unit test 12 pad audible.
- Visual dari kode (egui), tanpa aset gambar UI — sama seperti
  referensi terbukti tidak membawa aset gambar UI.
- Pola rilis setup+portable isi payload sama (exe, VstHost, vcam
  DLL, scrcpy, LICENSE, THIRD_PARTY_NOTICES, README, ikon) +
  SHA256SUMS + PROVENANCE.md. Hasil extract referensi hanya audit
  lokal, tidak ada kode/asetnya yang disalin ke AdiStudio.

### Build / installer 1.0.4
- `cargo test`: 68 passed, 4 ignored (incl. UDP loopback send
  blocked by sandbox EPERM, reason recorded on the test).
- MSVC release via cargo-xwin, static CRT (no VCRUNTIME/MSVCP/
  api-ms-win-crt imports in strings check), PE32+ GUI x64,
  version 1.0.4. Wine demo screenshot
  `screenshots/main-104.png` inspected: no tofu/overlap.
- NSIS installer `app/AdiStudio-Setup.exe`: 18095803 bytes,
  SHA256 088bba62ba0f64c29cd1a9bb43bc21841b3904989a4d4ac6815515ba615e98d0.
- repo/ synced from app/ + docs (no publish/push in this pass).

## 1.0.5 — reference dissection + bug-fix phase (2026-12-25)

REFERENCE_DISSECTION.md: v1.6.8 reference statically dissected
(interoperability only; no code/assets/branding/bridge/MediaSDK
copied; binary kept in binary-audit/, never in repo). Setup
28,419,584 B sha256 2a2d0313…, Portable 22,974,512 B e4befa64…,
exe 15,882,752 B 38d9dc8d…, payloads identical 147/147 files.
Reference = Rust/egui UI + JS bridge in TikTok Electron host +
MediaSDK downloaded at runtime; AdiStudio stays clean-room Rust.

Concrete AdiStudio deficiencies proven by dissection + code audit,
fixed with regression tests:
- LIVE/chat: no reconnect/heartbeat/fragment handling, generation
  race on rapid reconnect, 30s quiet-chat socket death → backoff
  1→30s (max 8, fatal auth/not-live stops), generation guard,
  heartbeat ping, fragment reassembly. Tests: backoff caps.
- Seq cursor: TTS/observe froze at 300-event ring cap → monotonic
  seq. Test: 305 pushes, cursor 300 → 301..305.
- Alert Box banner never expired → 6s TTL.
- Soundboard/media >0.5s chopped by backlog trim → trim only
  mic/desktop. Test: 2s ramp drains intact in order.
- Beauty-only sliders dead (early-return) → fixed + pixel test.
- LUT hash+lock per pixel → resolved once per source/frame.
  Slideshow read_dir+sort per frame → 5s cache.
- HTTPS no connect timeout / unbounded body / silent truncation →
  5s connect timeout, 8 MiB cap, errors surfaced.
- Visual: Controls dock clipped at right edge (dock widths summed
  100% + gaps) → gaps reserved; default scene composition polished.
- Repaint unconditional 66ms → adaptive 66/500/1000ms (active/
  idle/eco). SPS + Face AR tensor panic guards.

### Tests/build 1.0.5
- cargo test: 74 passed, 0 failed, 4 ignored.
- MSVC/static-CRT build + NSIS installer + Wine screenshot: see
  release notes / final report of this phase.

### Still ADA TAPI BEDA / LAPTOP-ONLY
Boost in-app purchase, official Viewer Wishes gift bar, multi-guest
platform invite, mid-live metadata, signing-protected writes;
QR/login, real LIVE chat/gift, WGC/camera/WASAPI/per-app, virtual
camera, mobile cast, MF hardware encode 1080p60 realtime, RAM/CPU
on Ximena's laptop. Bar 100% NOT reached; do not claim/notify 100%.

## 1.0.6 QR login fix + Login Otomatis dari Browser (2026-12-25)

Ximena: QR login confusing and always failing; asked for automatic.
Root causes found vs open-source reference
(Hexer-7/Tiktok-export-sessionid-from-url): get_qrcode must be POST
with next+aid=1459 after seeding ttwid from /login/qrcode, the QR
URL field is data.qrcode_index_url (old code read data.qrcode, so it
could never succeed), check_qrconnect lives on web-va with
passport_csrf_token cookie + x-tt-passport-csrf-token header, poll
~1.5s, statuses new/scanned/confirmed/expired, sessionid arrives as
Set-Cookie on confirm. All fixed; QR auto-polls in a thread,
auto-refreshes on expiry, Indonesian step-by-step UI
(Profil > menu > Kode QR saya > scan > Konfirmasi).

Login Otomatis dari Browser (new src/browser_login.rs): explicit
consent checkbox, detects Edge/Chrome/Brave/Firefox profiles of the
user on this PC, Chromium Local State DPAPI key + AES-256-GCM v10
cookie decrypt (v20 app-bound reported honestly), Firefox
cookies.sqlite plaintext, own minimal read-only SQLite parser,
account verified via account/info and shown for confirmation before
saving to DPAPI session storage. "Buka TikTok di Browser + Tunggu
Otomatis" polls import for 5 minutes with cancel. Cookies never
logged, never sent anywhere except TikTok.

Tests: QR status/response parse, session redaction, Chromium v10
decrypt roundtrip + wrong-key failure, SQLite fixtures
(tests/fixtures/{chromium,firefox}_cookies.db generated with python
sqlite3), column-name parse. cargo test: 79 passed, 0 failed,
4 ignored. Real QR scan and real browser import still need proof on
Ximena's laptop/account. Bar 100% NOT reached.

## 1.0.7 — exactness phase: Extension Hub / phone popups / Live Feed settings / diagnostics (2026-12-26)

Method: GAP_TABLE.md (every reference menu/dialog/setting/flow vs
AdiStudio, exact/close/different/missing/unproven) from
REFERENCE_DISSECTION + REFERENCE_INVENTORY + BINARY_AUDIT + current
source. Clean-room only; no code/assets copied, reference binary not
run, extracted material stays local audit.

Implemented + server-proven:
- Top quick bar like reference: Camera & Devices / Audio / LIVE
  Widgets / Remote / Extension Hub / Tutorial / Docs (all wired).
- Extension Hub separate dialog: 9 components with real detected
  status (bundled scrcpy presence, camera count, embedded YuNet,
  browser engine, plugin count, AirPlay receiver + Bonjour,
  virtual camera), open/manage actions, refresh. Pure status logic
  unit-tested (extension_components_status_from_facts).
- Camera & Devices separate dialog: camera/capture-card list with
  Add as Source + Refresh, five phone entries.
- Five separate phone popups: Android USB, Android Wi-Fi (IP:port),
  Direct USB Webcam Android 14+ (scrcpy --video-source=camera,
  lens front/back, rotation 0/90/180/270, phone mic; pure arg
  builder unit-tested), iPhone USB (honest proprietary limit +
  Add Mobile Cast RTMP source), iPhone AirPlay (Bonjour Service
  check via sc query parse unit-tested + Re-check, Start launches
  user-installed receiver only, Disconnect/Putuskan kills exactly
  the launched child process).
- Live Feed: header V/L/G counts, All/Chat/Gifts/Activity filter
  (predicate unit-tested, persisted), show-join toggle, event text
  size, chat hint "Say something..." / "Katakan sesuatu...".
- Live Feed Settings / LIVE Widgets dialog: filter, widgets
  toggles, chatbox message limit, per-event alert sound (gift/
  follow built-in pad into mix + Test), custom CSS field stored in
  profile, TTS toggle + blocked-users list (enforced in tick,
  unit-tested), pop-out always-on-top/opacity/click-through/
  pinned join bar (persisted profile fields, serde defaults so old
  profiles load).
- LIVE Diagnostics sample ring: 1 sample/sec, 20 recent + 360
  minute snapshots kept in memory, table in Self-Test window,
  included in exported report; CPU/GPU unread shown "-" never fake
  0% (status bar too). Ring caps unit-tested.
- Profile fields +12 (live_feed_*, alert_sound_*, alert_custom_css,
  tts_blocked_users, popout_*, pin_join_bar, chatbox_message_limit).

Tests/build: cargo test 83 passed, 0 failed, 4 ignored (79 before
+ 4 new exactness tests). MSVC static-CRT release build via
cargo-xwin (PE32+ GUI x64, no VCRUNTIME/MSVCP/api-ms-win-crt
imports in strings check), version 1.0.7 everywhere. NSIS per-user
installer with logo: app/AdiStudio-Setup.exe 18,175,572 bytes,
SHA256 5b9e04e97a6a509cd854554ea8fffd7be29da2dfb51df6e1e9b0b330d80dba2c.
Wine screenshots personally inspected, no tofu/overlap:
screenshots/main-107.png (quick bar, filter, Say something...,
CPU - GPU -), hub-107.png, camera-devices-107.png,
phone-airplay-107.png (Bonjour honest status under Wine),
livefeed-settings-107.png. Minor pre-existing: second Scenes
template button truncated at this window width; Wine has no
camera/scrcpy next to the exe so Hub honestly shows amber there
(installed build bundles scrcpy).

Still different / unproven (honest, GAP_TABLE.md): Boost in-app
purchase, Viewer Wishes official gift bar, multi-guest platform
invite, signing-protected writes, iPhone USB proprietary, AirPlay
receiver not bundled (GPL), detached Studio Preview, host notices
modal vs floating, dialog bodies partly English-only, default
1280x720|30 vs reference 1920x1080|60 (preset exists). All
laptop/account verification still pending: install/RAM/CPU, WGC/
camera/WASAPI, QR + automatic Brave login, real LIVE
chat/gift/alert/wishes/goal/pause/dual, phone cast physical
(Android webcam lens/rotation/mic, AirPlay + Bonjour on her PC),
virtual camera, MF hardware encode 1080p60 realtime, Self-Test
report from her laptop. Bar 100% NOT reached; do not claim/notify
100%. Not published/pushed in this pass (parent handles approval).

## 1.0.8 exactness phase 2 (2026-12-26)
- Menu bar exactly File/Edit/View/Docks/Tools/Help; Scenes/Sources are
  Edit submenus (no function lost), structure regression-tested.
- Detached Studio Preview: separate viewport window, View toggles for
  show + Program/Preview, F11 fullscreen, scene/resolution/LIVE header.
- Host notices float top-right, 8s auto-expire, dismissible (was modal).
- Dialog bodies bilingual ID/EN: 120+ tr2 strings + bilingual window
  titles/headings; some deep settings labels remain EN (GAP_TABLE close).
- iPhone USB preflight: real usbmux reachability check
  (127.0.0.1:27015) + CoreDevice guidance; capture wiring pending
  real iPhone/laptop proof. Research RESEARCH_108_PLATFORM.md:
  Boost purchase / Viewer Wishes gift bar / multi-guest native still
  no lawful contract/client (multi-guest RTC blocker), signer still
  no clean-room implementation; handoffs remain honest.
- Tests: cargo test 85 passed, 0 failed, 4 ignored. MSVC static-CRT
  PE32+ GUI x64, no VCRUNTIME/MSVCP/api-ms-win-crt strings. Installer
  NSIS per-user + logo: app/AdiStudio-Setup.exe 18,155,826 bytes,
  SHA256 15c2ddc4075cdab7b7ef36ce5ff6bfa3aac084e14ac9baf47446c61b494c3fcd.
- Wine screenshot screenshots/main-108.png inspected: 6 menus, quick
  bar, floating "Profile saved." notice top-right, no tofu/overlap.
  Detached window stacks behind main under Wine; laptop-unproven.
- Bar 100% NOT reached. Still different: Boost purchase, Wishes gift
  bar, multi-guest invite, signing, iPhone USB capture wiring,
  AirPlay receiver not bundled. Unproven: all laptop/account items.

## 1.0.9 exactness phase 3 (2026-12-26)
- iPhone USB capture wired: idevice =0.1.68 (MIT, ring backend,
  features usbmuxd/core_device_proxy/tunnel_tcp_stack/display_stream/
  pair) in dedicated tokio thread; usbmux discovery, Trust pairing
  (pair_once states), iOS >=17.4 gate, Developer Mode error mapping,
  RSD displayservice check, audio+video offers (same session id),
  RTP/HEVC depacketize to Annex-B, MF HEVC decode (NV12 -> RGBA) into
  source pipeline, frame-ACK/RCTL/liveness/PLI-FIR, Connect/Disconnect
  + live status in popup. Audio packets counted, not decoded (codec
  unconfirmed). Spike build-proven Linux + MSVC; conventions
  clientSupportedFeatures=140/display_id=1/RTCP dest port/CallInfo
  values unproven on device. Needs her iPhone+laptop.
- Compact/neat UI: spacing/padding tightened globally, docks aligned,
  22px control rows, Scenes template truncation fixed.
- Animation: egui transitions 0.12s, host notice slide+fade, VU
  smoothing; no heavy repaint. Dialog fade not implemented (egui
  Window limit), stated honestly.
- Settings bilingual completion: 72 strings incl. hotkey names.
  Remaining EN: About probe rows, resolution warning.
- Account-test fixes: data.user.roomId + string status; QR
  error_code 7 RateLimited waiting + backoff, thread survives;
  missing passport_csrf_token warning, Login Otomatis main path;
  im/fetch HTTP status+body size in error; end-LIVE documented (no
  verified room/finish; stop notice honest).
- Tests: cargo test 91 passed, 0 failed, 4 ignored (incl. iphone,
  room-response, QR rate-limit regressions). MSVC static-CRT release
  AdiStudio.exe 33,502,720 B PE32+ GUI x64, no VCRUNTIME/MSVCP/
  api-ms-win-crt strings. Installer app/AdiStudio-Setup.exe
  18,632,087 B, SHA256
  6b721ea091b9209d782f14ac66a474190d4dff412e14ecc85bfd3d82e6d2e069.
- Screenshots screenshots/main-109.png, main-109-compact.png,
  iphone-usb-109.png inspected: compact, aligned, no truncation/
  overlap/tofu. Animation feel not provable in screenshots.
- Bar 100% NOT reached, not claimed. Hardware/account proof pending:
  iPhone USB on her device, QR/automatic login, real LIVE/chat,
  Self-Test report.

## 1.0.10 login fixes (2026-12-26)
- Laptop evidence 07:54 WIB: QR scan recognized (Review login
  request, Bandung) but check_qrconnect error_code 7 from first
  poll on residential IP; 07:57 WIB Login Otomatis waited forever
  while Brave was logged in. Both root-caused in our code, not
  her network/account.
- QR: request shape matched to reference interface facts (bare
  get_qrcode next+aid=1459, passport_csrf_token Set-Cookie, ttwid
  after, web-va cookie-only check + CSRF header, 0.7s, no www
  fallback). Own code, no copying.
- Browser import: WAL sidecar replay, Brave Beta/Nightly, exact
  .tiktok.com host match, v20 session honest error, per-profile
  scan report surfaced in UI instead of silent waiting.
- Tests: cargo test 93 passed, 0 failed, 4 ignored.
- MSVC static-CRT AdiStudio.exe 33,512,448 B PE32+ GUI x64, no
  VCRUNTIME/MSVCP/api-ms-win-crt strings. Installer
  app/AdiStudio-Setup.exe 18,635,692 B, SHA256
  9265cc67f606426119cb54a07e89084b3af75dc83b7a2c3758ff0b03ceb4030d.
  Not pushed/published by this agent; parent handles GitHub.
  QR + automatic login remain unproven until her laptop retry.

## 1.0.11 updater / locked Brave / QR research (2026-12-26)
- Updater: installer streamed under 64 MiB cap + incremental SHA256;
  sums 64 KiB; JSON 8 MiB. Root cause was 8 MiB cap on 18.6 MiB asset.
- Brave locked DB: Windows share_mode(0x7) read of Cookies/-wal;
  summarized scan report.
- QR: RESEARCH_111_QR.md (Hexer-7 facts only/unlicensed, twitcher
  real-browser pattern, error 7 = cooldown wait). Firefox header
  shape, immediate first poll, escalating backoff/stop, diag status.
  QR confirm still unproven.
- Tests: cargo test 97 passed, 0 failed, 4 ignored.

## 1.0.12 (2026-12-26)
Login rebuilt on proven reference pattern: isolated TikTok login
window (own profile, real /login/qrcode page, session imported
locally with consent). Research: RESEARCH_112_LOGIN.md. 98 tests
passed. Login NOT proven until Ximena's laptop.

## 1.0.13 server-side login proof (2026-12-26)
- Synthetic isolated Chromium profile fixture
  (tests/fixtures/isolated_profile): WAL-mode Cookies, sessionid
  only in uncheckpointed -wal, v10 AES-256-GCM, DPAPI-shaped Local
  State (identity unprotect off Windows). Main DB alone has no
  TikTok session; import via WAL replay + decrypt finds it;
  scan_profiles first-found + Indonesian report verified.
  Test isolated_profile_wal_session_imports.
- Polling bug: verification was on UI thread and failure ended
  wait-mode polling; stale rejected session blocked fresh login.
  Now verified in polling thread, rejected fingerprints ignored,
  waiting continues; timeout/cancel unchanged (5 min / Batal).
- Candidates Edge>Chrome>Brave browser-major across PF(x86)/PF/
  LocalAppData; spaced --user-data-dir single-arg test.
- cargo test 101 passed, 0 failed, 4 ignored.
- Login still NOT proven on Ximena's laptop (real DPAPI, Edge
  window, TikTok confirm, LIVE). She was not asked to test.
