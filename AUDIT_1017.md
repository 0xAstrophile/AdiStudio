# AdiStudio 1.0.17 — Full Menu / Feature / Visual Audit

Date: 2026-12-26. Scope: every menu, dock, dialog, Settings tab and
visible control in `app/src/main.rs` (+ handler tracing into
model/engine/compose/capture/extras/platform). Rule applied: a control
must (a) do something real, (b) honestly explain a platform limit, or
(c) be removed. No dummy/placeholder/dead controls.

## Dummy / dead controls found in 1.0.16 and fixed in 1.0.17

| # | Found | Fix in 1.0.17 | Evidence |
|---|-------|---------------|----------|
| 1 | iPhone USB source never started: `SourceKind::is_capture()` omitted `IphoneUsb`, so no provider was spawned; Connect added a permanently black source | `IphoneUsb` added to `is_capture()`; provider spawns, status populates in popup/Properties | model.rs `is_capture`, unit test |
| 2 | Custom CSS field stored but applied nowhere, label claimed otherwise | Field removed from Live Feed Settings (profile field kept for compat) | main.rs live_feed_settings_dialog |
| 3 | Chatbox "messages" limit ignored (compose hardcoded 6 lines) | Limit threaded through `render_scene`/`render_scene_output` into compose | compose.rs signature + tests |
| 4 | "Check automatically" (updates) never read at startup | One background-thread check at startup, notice only if newer and not skipped; UI never blocks | main.rs startup_applied/auto_update_checked |
| 5 | Memory Guard only changed status-bar text | Now scales preview render size + caps preview repaint (Reduced 100 ms, Eco 500 ms); output unaffected; status shows "RAM tight" only when active | render_texture + repaint logic, memguard tests |
| 6 | Web Remote label promised "token QR", no QR rendered | Real QR of the token URL rendered in Extras, with do-not-share warning | extras_window, qrcode crate |
| 7 | Manual cookie login error written to a field hidden in collapsed QR section | Error shown under the manual form and as a notice | signin_dialog |
| 8 | About showed hardcoded "AdiStudio 1.0.11" (two places) | `env!("CARGO_PKG_VERSION")` both places | main.rs |
| 9 | Shortcuts dialog listed Ctrl+P (no such binding), omitted Ctrl+Z/Y/Ctrl+0 | List corrected, bilingual, points to Settings > Hotkeys for bindable actions | shortcuts dialog |
| 10 | Click-through label said Ctrl+Shift+L (that toggles streaming) | Label now says turn it off in the same dialog to unlock | live_feed_settings_dialog |
| 11 | Reset Filters reset only 7 of ~20 fields | Resets all filter fields from a fresh Source (sharpen, rounded, border+color, beauty x3, chroma, LUT, Face AR, CSS preset) + notice | filters_dialog |
| 12 | Border color stored but had no UI | Color picker added in Filters | filters_dialog |
| 13 | Multitrack label said "(MKV/MP4)", engine only gives extra tracks for MKV | Label "MKV only" + inline warning when MP4/FLV selected | Settings > Output |
| 14 | Encoder Auto and Hardware MF behaved identically | Auto = hardware if present else silent software; Hardware only = honest error if none; labels explain | engine.rs + Settings > Output |
| 15 | Docks menu did not toggle bottom docks (duplicated View) | Docks menu now really shows/hides Scenes/Sources/Mixer/Transitions/Controls (+ Live Feed/Soundboard); widths redistribute | ui() dock_visible |
| 16 | Pause LIVE pressable while not LIVE | Disabled unless streaming, tooltip explains LIVE keeps running | dock_controls |
| 17 | Template overwrote scene with no undo | Undo point pushed first, hover + notice say Ctrl+Z undoes | apply_template |
| 18 | Duplicate/Delete Source with no selection silently pushed undo | Notice "pick a source first", no undo pollution | duplicate_source/delete_source |
| 19 | Properties gear / Fit / Fill with wrong/no source: silent | Notice explaining what to do instead | dock_sources, fit_source |
| 20 | Export profile silently overwrote same filename | Timestamped filename, notice shows path | File > Export |
| 21 | Auto-Scene rules and plugins could not be deleted | Delete rule button; plugin Remove (deletes its folder, labelled) | extras_window |
| 22 | PluginOverlay from Add Source had no path field (empty source) | Path field shown in Add Source for PluginOverlay | add_source_dialog |
| 23 | Font Apply gave no feedback | Notice: applied / type a name first / not installed hint; DejaVu fallback preserved | Settings > General, apply_named_font |
| 24 | Saved UI scale/font not applied at startup; Ctrl+0 semantics unclear | Applied once at startup; Welcome explains reset | ui() startup_applied |
| 25 | Status bar permanent "CPU - GPU -" + raw RAM diag + RTMP Manual button | Simplified: state/timer, resolution/FPS/bitrate/dropped, Settings; detail in Self-Test | ui() status bar |
| 26 | Selection handles drawn on 4 corners, resize only bottom-right; label white-on-video unreadable | Only real handle drawn; label on dark chip | canvas |
| 27 | Manage Broadcast: title max 32 not enforced/counted; Go LIVE button still said Go LIVE while live (and stopped) | Counter + truncate at 32; button becomes "Akhiri LIVE" while streaming; category quick-picks | manage_broadcast_dialog |
| 28 | Boost budget in unexplained "minor units", USD silent | "Budget in US cents (100 = $1.00)" + live "= $x.xx" conversion, final price on official page | boost_dialog |
| 29 | Viewer Wishes in Tools toggled with no visible state | [x]/[ ] state + notice | Tools menu |
| 30 | Duplicate "LIVE Diagnostics" opened same window as Self-Test | Removed; one Self-Test entry | Tools menu |
| 31 | iPhone popup contained confusing "Add Mobile Cast (RTMP)" button | Replaced with one-line alternative hint | phone_popup_dialog |
| 32 | i18n unknown-key fallback leaked memory per frame (Box::leak) | Static fallback string | i18n.rs |

## Anti-confusing UX

- Main flow labels (ID): Masuk → Tambah Sumber (+) → Suara
  Komputer/Mikrofon → Atur Siaran → Mulai LIVE. Welcome dialog shows
  the 3-step first-LIVE path; Tutorial rewritten bilingual with the
  same labels.
- Controls: multi-line login hint replaced by one clickable line
  ("LIVE sebagai @nama" / "Belum login - klik untuk masuk").
- Live Feed: "V/L/G" cryptic counters → Penonton/Suka/Hadiah;
  duplicated stats table removed (one status line); chat area flexes
  instead of fixed 200 px; unofficial warning is one calm line +
  tooltip; "Pop out" renamed "Jendela Statistik" (it shows stats,
  chat stays in the dock — now said honestly).
- Mixer: no-signal warning is one line + "Cek" button opening
  Settings > Audio; Mute/Bisukan, Muted/Senyap (white on red).
- Source kinds have Indonesian labels (`label_id()`), used in
  Add Source.
- Technical terms explained inline: Gift ID number, Boost cents,
  Chroma Key (layar hijau), LUT (.cube color filter), Text-to-Speech
  (bacakan chat), Double Layout preview-vs-output, Fit/Pas vs
  Fill/Penuhi tooltips, Jeda Tampilan (LIVE keeps running).

## Visual (restrained, no AI slop)

- One type scale (16/12.5/12.5/11/11.5 mono), widget radius 5,
  window radius 8, flat (no shadows), border strokes, hover/active
  foregrounds, warn/error/hyperlink colors, selection tint.
- Calm selection: tint + white text + accent instead of full blue
  fills (scenes, sources, orientation, Studio Mode, Settings tabs,
  Add Source kinds). Contrast fixes: white on red (Senyap), dark
  text on amber (Jeda active), BLUE_TEXT for links/chips.
- Dock headers stronger than content; icon buttons 26x24, hover
  lighter (was darker), eye-off slash neutral.
- Responsive: quick bar hides below 1180 px logical width (all
  actions remain in Tools), Live Feed 288→240 px below 1150 px,
  bottom docks resizable 180-300 px with per-dock scroll (no
  clipping), toolbar wraps, Settings tabs wrap + body scrolls,
  Properties/Filters scroll, min window 1024x640.
- DejaVu Bold loaded; named-font keeps DejaVu fallback (less tofu).

## Performance

- Capture: WGC frames throttled to ~30 fps before buffer copy
  (was display refresh rate, ~1 GB/s at 1080p60); BGRA→RGBA
  in-place R/B swap (one allocation less per frame); BitBlt caches
  HWND/DC/bitmap; camera format capped ≤30 fps and now reports
  frames_received/last_frame.
- Preview: dirty-check cache — static scenes reuse the texture
  instead of compose+upload every repaint; dynamic kinds bypass.
- Profile autosave only writes when the profile hash changed.
- Memory Guard wired (above). Repaint stays adaptive
  (66 ms active / 500 ms idle / 1000 ms eco).
- Not touched: proven audio recovery, RTMP publish, WGC→BitBlt
  stale fallback logic.

## Honest platform limits (unchanged, still labelled in-app)

- LIVE chat/gift reading: signing-protected `im/fetch`; platform
  refused it on a real LIVE (HTTP 200, empty body). App says so
  once, no fake chat.
- Boost purchase: eligibility/payment in official Promote page;
  AdiStudio prepares the plan and hands off.
- Viewer Wishes: local standings from real gift events; official
  gift-bar publishing not proven.
- Multi-guest platform invite: no verified lawful endpoint; guest
  feed is real RTMP.
- AirPlay: receiver is GPL; only launched if user installed one.
- Mid-live title/category update: best effort, platform may refuse.
- Unofficial client: account restriction risk stated in-app.

## Verification

See release notes / parent report for test counts, build hashes and
Wine screenshots. Real-account/LIVE/hardware behaviour still needs
the user's laptop; 100% exact-match is not claimed.
