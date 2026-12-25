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

## 1.0.3 additions

- **scrcpy v5.2 bundled** (official unmodified win64 release,
  SHA256 f5f70ed1f7fa09577f1b6d79743623bfd52f325c5e4d3c37eec6771d8234e0fa)
  as a separate subprocess in `scrcpy/`: scrcpy/adb Apache-2.0
  (LICENSE.txt + NOTICE-platform-tools.txt included), FFmpeg 9.1
  and libusb LGPL-2.1-or-later DLLs (LGPL-2.1.txt included,
  corresponding source at ffmpeg.org/releases and
  github.com/libusb/libusb, DLLs replaceable by the user), SDL3
  zlib, dav1d BSD-2-Clause, zlib. See
  `scrcpy/NOTICE-AdiStudio.txt`. No GPL/AGPL component bundled.
- **ReaStream VST host**: AdiStudio-VstHost loads the user's own
  installed ReaStream VST2 DLL (ReaPlugs). No Cockos or Steinberg
  code/binaries are bundled or copied; ABI definitions are own
  functional-interface code.
- **TTS fallback voice**: own formant synthesizer, no model/engine
  bundled. Windows SAPI / espeak-ng used when present.

- **YuNet face detection model** (`face_detection_yunet_2026may.onnx`,
  229,738 bytes, SHA256 ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0)
  — MIT License, Copyright (c) 2020 Shiqi Yu, via OpenCV Zoo;
  full text in `assets/YUNET_LICENSE.txt`. Inference via **tract**
  0.23.12 (MIT OR Apache-2.0), pure Rust, no native ML runtime.
