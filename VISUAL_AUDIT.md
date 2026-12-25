# AdiStudio — Visual Audit vs Reference

Reference: public screenshots of `wans-studio/tiktok-studio-rust---by-jiwandev`
(promo gallery v1.6.8) and upstream `hayzeedsukacuking/tiktok-studio-lite`
(real workspace screenshots: workspace-live-feed, studio, add-source).
No assets or code copied; layout/labels/colors observed only.

## Reference layout (observed)

- Top menu bar: `File  Edit  View  Docks  Scenes  Sources  Tools  Help`,
  right side: scene/profile name + status icon.
- Main row: canvas preview left (~62% width, dark), Live Feed right
  (header with green dot, viewer/like/gift counts, pop-out/pin/gear,
  event cards, chat input at bottom).
- Under canvas: zoom `- 30% +`, `Scale to Window` dropdown,
  right-aligned `1920 x 1080 | 60 FPS`.
- Source toolbar row: selected source name, `Properties`, `Filters`,
  `Pos`, `X/Y/W/H` numeric fields, `Fit Fill Stretch Center Flip H
  Flip V Reset`.
- Bottom dock row, five panels:
  1. Scenes: `Landscape | Portrait` toggle, `Double Layout` button,
     scene list (active = blue), `+ 🗑 ↑ ↓`, `Import`.
  2. Sources: orientation label right, source rows with type icon,
     eye + lock icons (locked = amber), `+ 🗑 ⚙ ↑ ↓`.
  3. Audio Mixer: Desktop Audio + Mic/Aux channels, dB readout,
     segmented VU meter (-60..0), blue fader, speaker/mute icon,
     gear + overflow at bottom.
  4. Scene Transitions: `Fade` dropdown, `Duration 300 ms`.
  5. Controls: `Start Streaming` (red) + `Manage Broadcast`,
     `Start Recording`, `Studio Mode`, `Settings`,
     `Boost | Refresh | Account`.
- Status bar: `● Offline` left; right `Target 6000 kbps · 60 FPS`,
  `Drops 0`, `CPU 0%`, `GPU 0%`, red `Sign In`, gear.
- Studio Mode: Preview left, Program right, blue `Transition`
  button between, `Fade 300 ms` caption.
- Add-source dialog: dark card, title with icon, `Create new`
  dropdown, Name field, device/window dropdown + refresh,
  `Make source visible` checkbox, `Cancel` / blue `Add`.
- Colors: near-black blue-grey background (#0b0e14-ish), panels
  slightly lighter with 1px borders, blue selection (#2f6bff-ish),
  red LIVE/record accents, amber lock, green online dot.
- Selected source on canvas: red outline + square handles +
  name/size label above.

## Stage 1 differences (to fix)

| # | Reference | Stage 1 | Fix |
|---|-----------|---------|-----|
| 1 | Menu bar File/Edit/View/Docks/Scenes/Sources/Tools/Help | Logo + orientation + Record/Go LIVE top bar | Rebuild top as menu bar; every menu item must work |
| 2 | Canvas left, Live Feed right | Canvas center, properties right | Move canvas left; right panel = real stream/event panel (no fake chat) |
| 3 | Zoom + Scale to Window + resolution/FPS readout | none | Implement zoom/scale modes + real readout |
| 4 | Source toolbar Properties/Filters/Pos/X/Y/W/H/Fit/Fill/Stretch/Center/Flip/Reset | none | Implement all, each functional |
| 5 | Bottom five docks | Left scenes/sources, right mixer/properties | Rebuild bottom dock row: Scenes, Sources, Audio Mixer, Scene Transitions, Controls |
| 6 | Landscape/Portrait toggle in Scenes + Double Layout | Orientation combo in top bar | Toggle in Scenes panel; Double Layout only if real dual canvas works, else omit |
| 7 | Source rows eye/lock icons, type icons | Text Show/Hide/Lock buttons | Icon-style rows, amber lock |
| 8 | VU meter segmented + dB + blue fader | Stored-volume bar (fake) | Real metering from captured audio |
| 9 | Scene Transitions Fade + duration | none | Real cut/fade transition in program output |
| 10 | Controls Start Streaming/Manage Broadcast/Start Recording/Studio Mode/Settings/Boost/Refresh/Account | Record/Go LIVE buttons (placeholder) | Real controls; Boost/Account omitted unless real; Refresh = re-probe devices |
| 11 | Status bar Offline/Target/Drops/CPU/GPU/Sign In | Status text + scene name | Real status: offline/live/record, bitrate target, dropped frames, CPU; Sign In replaced by Stream Key settings (no fake login) |
| 12 | Studio Mode Preview/Program/Transition | none | Implement |
| 13 | Add-source dialog with device picker | Menu adds placeholder source | Dialog with real device/window/monitor enumeration |
| 14 | Red selection outline + handles + label | Teal outline | Red outline, square handles, name/size label |
| 15 | Blue selection, near-black panels | Purple-tinted panels, pink accent | Match observed palette |
| 16 | Live Feed event cards + chat input | Placeholder panel | No fake chat: panel shows real session events + stream stats; chat input omitted until a real, safe chat path exists |

## Rules

- Every visible control must do something real. Anything not yet
  working is removed from the UI, not labelled "coming soon".
- AdiStudio name/logo only; no TikTok branding, no copied assets.

## Final re-audit (2026-12-25, glyph pass)

The previous `screenshots/main.png` still showed tofu boxes before Live
Feed, source names, Scenes/Sources order buttons and Offline. Fixed:
all UI strings ASCII-only, drawn status dot, plain source names, Up/Dn
labels, embedded DejaVu Sans fallback font. New Wine screenshot
`screenshots/main.png` inspected: no tofu, no overlap/truncation; menu
bar now includes Docks; Live Feed has Pop out; Scenes dock has Import +
Double Layout. `screenshots/double-layout.png` shows landscape+portrait
preview side by side. Remaining visual deviations are listed as BLOCKER
items in AUDIT.md (chat/gift counts, Sign In, Boost/Account, pictogram
icons replaced by text labels).

## Update 2026-12-25 (unofficial-lawful phase)
Screenshot `screenshots/main.png` (Wine, demo profile, 1600x1000)
inspected personally: menu bar, canvas + Live Feed (Viewers/Likes,
Alert Box/Viewer Wishes toggles, Connect Live Feed, chat/gifts/follows
list, chat input + Send, unofficial-risk warning), source toolbar,
five docks with painter pictogram icons (eye/lock/plus/trash/gear/
up/down, no Eye/Open/Up/Dn/Props text), Controls with Start
Streaming, Manage Broadcast, Pause LIVE, Start Recording, Studio
Mode, Settings, Sign In, Boost, Start Virtual Camera, Refresh.
No tofu boxes, no overlap/truncation seen. Honest deviation: canvas
readout 1280x720 | 30 FPS for low-spec laptops.

## Update 2026-12-25 (100% gap-closing phase)
Settings now 9 tabs (Adaptive + Updates added), Boost dialog has plan
form + typed confirmation, Viewer Wishes labelled local, source search,
scene templates, transitions Slide/Swipe/Fade to Color in dock.
Screenshot regeneration in this environment failed (Wine loader /
libxkbcommon missing on server); screenshots/main.png from previous
phase remains the visual evidence and must be regenerated on Windows.
Known visual differences vs reference remain listed in
RESOLUTION_VISUAL_GAP.md (dock/Live Feed density, readout placement,
Controls row layout, status bar CPU/GPU).

## 1.0.2 screenshot (2026-12-25)
Wine/Xvfb toolchain restored on server (Xvfb :99 + ffmpeg x11grab).
screenshots/next-main.png inspected personally: menu bar, canvas +
Live Feed, zoom/Scale to Window readout 1280x720|30FPS, five docks,
pictogram icons, no tofu/overlap/truncated text in the main window.
Controls dock right edge is clipped by the Wine window frame in the
capture (window wider than frame), not by app layout. New Extras
window and Settings additions follow the same panel palette/labels.

## 1.0.3 visual (2026-12-25)
Main window layout unchanged from 1.0.2 screenshot evidence
(screenshots/next-main.png = last inspected main window; menu bar,
canvas + Live Feed, five docks, pictograms, no tofu/overlap).
New surfaces follow the same palette/labels: Tools > Self-Test /
Diagnostics window, Settings > Audio official ReaStream VST host
controls, Settings > Output GPU encoder probe lines.
Screenshot regeneration this phase produced a black Wine/Xvfb
frame (GL not presenting on this server; Linux build lacks
libxkbcommon-x11), so no new screenshot is claimed as evidence;
regenerate on Windows/laptop during LAPTOP_TEST.md.
