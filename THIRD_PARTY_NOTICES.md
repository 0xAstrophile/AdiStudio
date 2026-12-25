# Third-party notices

AdiStudio is MIT-licensed (see LICENSE). It uses these components:

- **OpenH264** (Cisco Systems) via the `openh264` / `openh264-sys2`
  crates — BSD-2-Clause. H.264 patent licensing is separate from the
  BSD copyright license; distributors should review their obligations.
- **soundkit-aac / soundkit-aac-lc** — MIT. Pure-Rust AAC-LC encoder
  (the optional FDK feature is disabled).
- **egui / eframe** — MIT OR Apache-2.0.
- **windows-capture** — MIT. **wasapi** — MIT. **windows** crate —
  MIT OR Apache-2.0.
- **nokhwa** — Apache-2.0. **cpal** — Apache-2.0.
- **rustls / webpki-roots** — Apache-2.0 / ISC / MIT and MPL-2.0
  (root store data) respectively.
- **image, serde, serde_json, ab_glyph, x11rb** — MIT OR Apache-2.0.
- **DejaVu Sans / DejaVu Sans Bold** fonts in `assets/` — DejaVu Fonts
  License (permissive, attribution retained here).

Full dependency license audit is part of the release process; all
dependencies are permissive (MIT / Apache-2.0 / BSD / ISC / Zlib /
Unlicense / Unicode). No GPL code is included.

- qrcode (QR login code rendering): MIT OR Apache-2.0.

## 1.0.2 additions (materials checked one by one)

- **Face AR**: own classical detector, no model bundled. Materials
  reviewed: rustface (BSD-2-Clause), YuNet model (MIT) + tract
  (MIT OR Apache-2.0), MediaPipe (Apache-2.0) — none bundled, to keep
  the low-spec laptop budget; limits stated in-app.
- **scrcpy** (Genymobile) — Apache-2.0. Not bundled; AdiStudio only
  launches a user-installed copy (or one placed next to AdiStudio).
  If bundled later, Apache-2.0 NOTICE + adb/FFmpeg/SDL licenses in
  the release zip must be included.
- **AirPlay receivers** (UxPlay / RPiPlay) — GPL-3.0. Never bundled
  or linked; only launched if the user installed one themselves.
- **ReaStream** (Cockos) — proprietary freeware, packet format/port
  not publicly documented. No Cockos binary bundled; receiver is an
  own UDP implementation with limits stated in-app.
- **Windows SAPI / Media Foundation** — operating-system APIs via the
  `windows` crate (MIT OR Apache-2.0); no third-party code bundled.
- **OBS / Streamlabs import** — own parsers for their JSON scene
  formats (facts only; OBS GPL-2.0+ code not copied).
- No GPL/AGPL code or assets from the reference/upstream projects
  are included; they were observed for features/screenshots only.
