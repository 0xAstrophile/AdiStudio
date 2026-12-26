# AdiStudio — Gap Table vs Reference wans-studio v1.6.8 (clean-room)

Updated 2026-12-26 (exactness phase, updated after 1.0.8 implementation; research RESEARCH_108_PLATFORM.md). Sources:
REFERENCE_DISSECTION.md, REFERENCE_INVENTORY.md (90 rows),
binary-audit/BINARY_AUDIT.md, VISUAL_AUDIT.md, AUDIT.md, current
app source. Clean-room only: no code/assets copied, reference binary
not run, no secrets extracted; extracted material stays in
binary-audit/ for local audit and is never in the repo.

Status: **exact** = same label/flow and server-proven;
**close** = same function, minor label/layout/default difference;
**different** = real implementation but materially different path;
**missing** = not present; **unproven** = implemented but only
Ximena's laptop/account can prove it. A row can be e.g.
"close + unproven".

## Menus, quick bar, main window

| Reference | AdiStudio v1.0.6 | Status |
|---|---|---|
| Menu bar File/Edit/View/Docks/Tools/Help (dissection) | File/Edit/View/Docks/Tools/Help; Scenes/Sources as Edit submenus, bilingual | exact (1.0.8) |
| Top quick bar: Camera & Devices, Audio, LIVE Widgets, Remote, Extension Hub, Tutorial, Docs | No quick bar; items scattered in Tools/Extras | close (1.0.7 implemented, laptop-unproven where hardware/account) |
| Canvas left ~62% + Live Feed right, zoom -/%/+, Scale to Window, readout right | Same layout; readout 1280x720 \| 30 FPS default (reference 1920x1080 \| 60) | close (default deliberate for low-spec; 1080p60 preset exists) |
| Source toolbar Properties/Filters/Pos/X/Y/W/H/Fit/Fill/Stretch/Center/Flip H/Flip V/Reset | Same | exact |
| Five docks Scenes/Sources/Audio Mixer/Scene Transitions/Controls | Same five, pictogram icons, source search | exact |
| Scenes Landscape/Portrait/Double Layout, templates, Import | Same | exact |
| Studio Mode Preview/Program + Transition, Cut/Fade/Slide/Swipe/Fade to Color + ms (default Fade 300) | Same | exact |
| Status bar Offline, Target kbps·FPS, Drops, CPU, GPU, Sign In, gear; unread CPU/GPU shown as — not fake 0% | Offline/LIVE/REC, Target, Drops, Encoder %, RAM guard, Settings/Stream Key; no CPU/GPU — readout | close (1.0.7) adds CPU/GPU — |
| Host notices floating top-right | Floating top-right notice, 8s auto-expire, dismissible | exact (1.0.8, server) |
| Welcome language + UI scale 100/110/125/150, Ctrl+0 | Same | exact |
| Bilingual ID/EN everywhere | 80+ i18n keys + 120+ tr2 dialog-body strings ID/EN, window titles bilingual | close (1.0.8; some deep settings labels EN) |
| Safe area 16:9 & 9:16 guides, snap red, lock red/amber, selection outline+handles+label | Selection/snap/lock present; safe-area guide not confirmed in code | close |
| Detached Studio Preview window (Program/orientation, F11) | Separate viewport window, Program/Preview toggle in View, F11 fullscreen, scene+resolution+LIVE header | exact (1.0.8, server) + unproven laptop |
| Edit Portrait separate + Top/Mid/Bot/Auto one-click | Portrait scenes + templates; no Top/Mid/Bot buttons | close |

## 26 dialogs / windows

| # | Reference dialog | AdiStudio v1.0.6 | Status |
|---|---|---|---|
| 1 | Welcome (language+scale) | Welcome dialog | exact |
| 2 | Tutorial 2-column ~780x480 + search | Tutorial + search | close (size/layout unproven vs reference) |
| 3 | Settings 9 tabs | 9 tabs same names/order | exact (see tabs below) |
| 4 | Sign In QR/browser | QR fixed + automatic browser login + manual fallback, ID steps | close + unproven (real scan/import) |
| 5 | TikTok Account (switch profiles, up to 12 upstream) | Account switch/logout dialog | close + unproven |
| 6 | Manage Broadcast (title/category/game tag/Boost Cards/bitrate slider) | Title/category/topic + room create + bitrate in Settings | close + unproven |
| 7 | Boost Cards | Boost dialog: status + plan + official Promote/panel handoff, no in-app purchase | different |
| 8 | Viewer Wishes + Add Gifts | Local standings from real gifts + panel handoff; no official gift bar, no Add Gifts catalog picker | different |
| 9 | Goody Bag local | Goody Bag local dialog | exact (local) |
| 10 | Alert Box + custom CSS | Alert Box toggle + banner 6s + CSS presets; custom CSS field not in dock | close (1.0.7) Live Feed settings |
| 11 | Chatbox/Counter/Timer (LIVE Widgets) | Chatbox + Counter/Timer sources, control in Extras | close |
| 12 | Extension Hub (offline component install) | No separate dialog; components in Extras | close (1.0.7 implemented, laptop-unproven where hardware/account) |
| 13 | Camera & Devices | No separate dialog; camera in Add Source/Properties, cast in Extras | close (1.0.7 implemented, laptop-unproven where hardware/account) |
| 14 | Phone popup Android USB | Button in Extras (scrcpy) | close (1.0.7) separate popup |
| 15 | Phone popup Android Wi-Fi | Button + IP field in Extras | close (1.0.7) separate popup |
| 16 | Phone popup Direct USB Webcam Android 14+ | Not present (scrcpy mirror only) | close (1.0.7 implemented, laptop-unproven where hardware/account) (scrcpy --video-source=camera) |
| 17 | Phone popup Cast iPhone USB | 1.0.9: full CoreDevice capture wired (idevice MIT): usbmux discovery, Trust pairing, iOS 17.4+ gate, Developer Mode check, displayservice RTP/HEVC depacketize, MF HEVC decode to source pipeline, Connect/Disconnect/status in popup; audio packets counted not decoded (codec unconfirmed). Build/test-proven only — needs real iPhone+laptop proof | close (implemented 1.0.9, hardware-unproven) |
| 18 | Phone popup Cast iPhone AirPlay + Bonjour check + Disconnect | Launch user-installed receiver only; no Bonjour check, no disconnect | close (1.0.7) |
| 19 | Soundboard 12 pads + custom | 12 synthesized pads + custom files | exact |
| 20 | ReaStream DAW | Native UDP 58710 receiver + official VST host, in Settings>Audio | close + unproven (real DAW) |
| 21 | Remote Control QR | Web Remote token + URL in Extras | close |
| 22 | Remote Control API | Token API 12 actions | exact |
| 23 | Plugins Manager | Scan/install example/add source in Extras | close |
| 24 | Auto-Scene Switcher | Rules in Extras | close |
| 25 | LIVE Diagnostics (20 samples + 360 minute snapshots, copy report) | Self-Test checklist + report; no sample table | close (1.0.7) sample ring |
| 26 | Engine & Updates / App Updates / Hotkeys / About / Live Feed pop-out | Updates tab, Hotkeys tab, About, pop-out always-on-top | close (pop-out: no 3-row header/opacity/click-through/pinned join bar yet) |

## Settings 9 tabs

| Tab | Reference contents | AdiStudio | Status |
|---|---|---|---|
| General/Umum | language, UI scale, system font + Default | Same + profile, orientation, memory guard | exact |
| Stream/Siaran | account/broadcast | RTMP URL/key, Go LIVE, YouTube double | different (account in Sign In/Account dialogs) |
| Output/Keluaran | encoder, video/audio bitrate, record folder/format, replay buffer | Same + multitrack, dual output, MF probe | exact |
| Audio | devices, multi-track, loudness | Devices, per-app, pro chain, ducking, loudness, ReaStream, TTS | exact |
| Video | canvas dimensions/FPS, orientation lock | Orientation + presets 720p30..1080p60 | close |
| Adaptive/Adaptif | auto-adapt ladder + adaptive lock | Auto-adapt step-down toggle; no lock bitrate/resolution | close |
| Hotkeys/Pintasan | 24 bindable actions | 24 bindable + Ctrl+1-9 | exact |
| Updates/Pembaruan | check, download & install, skip version | Same + SHA256-verified install | exact |
| About/Tentang | version/license | Version, license, hardware probe | exact |

## Live Feed / LIVE flow

| Reference | AdiStudio | Status |
|---|---|---|
| Header green dot, viewer/like/gift counts, pop-out/pin/gear | Dot + title + Pop out + Settings; counts as rows below, no gift count in header | close (1.0.7) header counts |
| Filter All/Chat/Gifts/Activity | No filter; all events listed | close (1.0.7 implemented, laptop-unproven where hardware/account) |
| Event cards avatar/comment/follow/join/like/share/gift | Text rows [Gift]/[Follow]/[Join]/[Chat], no avatar cards | close |
| Chat input "Say something..." | "Send a message to your LIVE chat..." | close (1.0.7) label |
| Pin/unpin comment, viewer list (20), Goody Bag | Same, local from real events | exact + unproven live |
| Alert Box per-event sound + custom CSS | Banner only; no per-event sound/CSS field | close (1.0.7) |
| TTS + banned words | TTS SAPI/fallback; no banned-words list | close (1.0.7) blocked users |
| LIVE Summary, LIVE Goal | Summary dialog; Goal official endpoints | close + unproven |
| Pause LIVE local (pause screen + mute, stream stays) | Same | exact + unproven live |
| Dual Canvas fallback single output | Dual encode; second URL optional | close + unproven |
| Boost purchase, Wishes gift bar, multi-guest invite native | Official handoffs only, honest labels; re-researched 1.0.8: no clean purchase/gift-bar contract, multi-guest signalling candidate but RTC media no clean client | different (evidence RESEARCH_108) |
| Signing handled by official runtime | No clean-room signer; protected writes may refuse, shown honestly | different |
| QR/browser login, session cookie (no DPAPI in reference) | QR + automatic browser import, DPAPI storage (better) | close + unproven |

## Capture / audio / encoder / mobile

| Reference | AdiStudio | Status |
|---|---|---|
| Display/Window/Game capture WGC + BitBlt no-yellow-border, anti-black-screen, forbid game inject | WGC display/window/game; BitBlt/inject options not confirmed | close + unproven |
| Camera/capture card format/FPS, HDMI audio auto-link | Camera MF + card detection + hint | close + unproven |
| Chroma/LUT/face beauty/AR stickers | Chroma, LUT, beauty, YuNet Face AR | close + unproven |
| Browser source transparent + per-source gain/mute | Edge CDP realtime + WebAudio/media audio; cross-origin media audio blocked by browser | different |
| Media source wide formats + HW decode + transition clone | MP4/MOV/MKV/WebM/AVI/WAV native + MF backend compile-only | close + unproven |
| Mixer Mic/Desktop/App, monitoring/balance/sync/mono, gate/comp expert/limiter/EQ/loudness/ducking, multitrack T1-T6 | Same class, server-tested DSP | exact (server) + unproven devices |
| VU segmented -60..0, double-click reset 0.0 dB | Segmented VU + dB; reset behaviour unproven | close |
| Encoder HW H.264/HEVC NVENC/AMF/QSV, 12-16 Mbps @1080p60 suggestion | MF HW path compile+probe, OpenH264 fallback; realtime 1080p60 unproven | close + unproven |
| Record MP4/MKV/FLV, replay buffer, virtual camera | Same; virtual camera MF Win11 own | exact + unproven |
| Android USB/Wi-Fi + phone camera lens/rotation/mic, scrcpy bundled | scrcpy v5.2 bundled, mirror launch; lens/rotation/mic options missing | close (1.0.7) webcam popup options |
| iPhone AirPlay + Bonjour, iPhone USB | AirPlay launcher+Bonjour; USB CoreDevice capture wired 1.0.9 (see row 17), hardware-unproven | close |
| Add Source shortcuts Android/iPhone direct | Generic Mobile Cast row only | close (1.0.7 implemented, laptop-unproven where hardware/account) Camera & Devices entry points |

## Logic / defaults / data

| Reference | AdiStudio | Status |
|---|---|---|
| ObsProfile 60 fields, portrait layers per scene, corrupt-profile recovery | ~50 fields own key names, global orientation, profile JSON save/load | close (1.0.7) adds Live Feed fields |
| HotkeyMap 24 actions, Ctrl+Shift+L pop-out lock, Ctrl+H highlight, Ctrl+0 scale | 24 bindable, Ctrl+0; pop-out lock/highlight unproven | close |
| Memory guard tree process, Eco pause, Low Power/Game 10 FPS | Own guard thresholds written, Eco/Low Power caps | close + unproven RAM |
| Diagnostics 20 samples + 360 snapshots, CPU/GPU from SDK/Windows, room ping | Self-Test only | close (1.0.7) |
| Update check ~4s after Welcome, deferred while LIVE/record, skip version | Auto-check toggle + skip; timing/defer unproven | close |
| Installer custom unsigned, dynamic CRT, PowerShell/reg.exe | NSIS per-user, static CRT, logo, shortcuts (better) | different (deliberate) |
| Session cookie plaintext at rest | DPAPI (better) | different (deliberate) |

## Only Ximena's laptop/account can prove (unproven)

Install/RAM/CPU on laptop kentang; WGC display/window/game, webcam/
capture card, WASAPI mic/desktop/per-app; QR scan + automatic Brave
login + account switch; Manage Broadcast room/eligibility/metadata;
real LIVE chat/gift/follow/like/viewer/chat-send/alert/wishes/goal/
boost/pause/dual; YouTube double with real key; scrcpy/AirPlay cast
from her phone; virtual camera in other apps; real browser widget;
VST editor + real ReaStream DAW receive; MF hardware encoder +
realtime 1080p60; SAPI TTS voice; long-session stability.
Evidence path: Tools > Self-Test report + exact error messages.

Bar 100% is NOT reached and must not be claimed until the unproven
rows pass on her laptop/account and the different rows close or are
explicitly accepted by Ximena as permanent.


## 1.0.9 phase-3 additions (2026-12-26)

- Compact/neat UI pass: tighter global spacing/padding, aligned dock
  heights, consistent 22px control rows, Scenes template buttons
  full-width stacked (truncation fixed, screenshot-verified).
- Subtle modern animation: egui hover/press/selection transitions
  (0.12s), host notice slide+fade in/out, VU release smoothing kept.
  No heavy continuous repaint; dialog fade not implemented (egui
  Window limitation) — stated honestly. Animation feel needs laptop
  eyes; screenshots cannot prove it.
- Settings inner labels bilingual completion (72 strings, hotkey
  action names included); remaining EN: About probe rows and a
  resolution warning (probe.rs/model.rs).
- Real-account test fixes (tests/account-test/FIXES.md):
  resolve_room_id reads data.user.roomId + string status; QR poll
  error_code 7 = RateLimited waiting with platform description +
  backoff, never kills login thread (20 consecutive hard errors to
  fail); missing passport_csrf_token warning (phone confirm refused
  on such networks, Login Otomatis dari Browser is main path);
  im/fetch error includes HTTP status + body size; end-LIVE: no
  verified room/finish endpoint (only finish_abnormal documented,
  params unverified) — stop notice now says LIVE ends shortly after
  push stops, not instantly.

## 1.0.10 login fixes (2026-12-26, laptop evidence)
- QR error_code 7 reproduced on residential laptop IP (Bandung):
  earlier datacenter-only diagnosis incomplete. Root cause was our
  request shape: seed-first order, extra SDK params, all-cookie
  header + Referer/Origin, www fallback poll doubling attempts,
  1.5s cadence. Fixed to reference interface: bare get_qrcode
  (next+aid only), passport_csrf_token from Set-Cookie, ttwid from
  /login/qrcode after, check on web-va cookie-only
  (ttwid+passport_csrf_token) + x-tt-passport-csrf-token, 0.7s
  poll, no fallback. Regression test
  qr_request_shape_matches_reference_interface. QR confirm STILL
  unproven until her laptop scan succeeds.
- Login Otomatis not detecting logged-in Brave: cookie DB copy
  ignored the -wal sidecar (fresh login lives there while Brave
  open), v20 session cookies and per-profile errors were swallowed
  into silent waiting. Fixed: WAL replay, Brave Beta/Nightly
  roots, exact host match, v20-session honest error, per-profile
  status lines in Sign In. Regression test
  wal_replay_applies_latest_pages. Import STILL unproven on her
  laptop until she retries.

## 1.0.11 updater + locked Brave + QR research (2026-12-26)
- Updater root cause: installer download reused https_request with
  8 MiB cap; 18.6 MiB installer always failed "Platform response
  too large". Fixed: https_download streaming (content-length/
  chunked/EOF), installer cap 64 MiB to .part + incremental SHA256,
  sums cap 64 KiB, JSON cap stays 8 MiB. Tests:
  stream_body_content_length_over_8mib_and_cap,
  stream_body_chunked_and_truncated,
  sha256_incremental_matches_one_shot. 1.0.9/1.0.10 must update
  manually once.
- Locked Brave: read_shared with share_mode(0x7) on Windows for
  Cookies + -wal; scan report summarized (counts, v20 named).
  Test summarize_scan_collapses_many_profiles.
- QR: RESEARCH_111_QR.md. Hexer-7 (unlicensed, facts only) +
  twitcher (real visible Chrome, error 7 = wait, don't reload).
  Adopted Firefox UA/Accept/Content-Type, immediate first poll,
  escalating backoff + stop after 8 limited polls, diag status
  (cookie names, csrf issued?). QR STILL unproven; cooldown likely.

## 1.0.13 server-side login proof
- Isolated-profile import proven server-side with synthetic
  Chromium fixture (WAL-only sessionid, v10 decrypt, scan report).
- Polling stale-session block fixed (verify in thread, rejected
  ignored, keep waiting). Candidates Edge>Chrome>Brave.
- Still unproven: real DPAPI, Edge login window, TikTok QR
  confirm, LIVE — only Ximena's laptop. Not asked to test.
