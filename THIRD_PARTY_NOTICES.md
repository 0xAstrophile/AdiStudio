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
