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
- **nnnoiseless** (RNNoise port) — BSD-3-Clause. Mic noise suppression.
- **flate2 / miniz_oxide** — MIT OR Apache-2.0. Gzip webcast payloads.
- **Adi AI head page** (`assets/ai-host-manusia.html`) and
  **Pak Guru AI classroom scene** (`assets/pak-guru-ai.html`) —
  created by Ximena herself and embedded byte-identical at her
  instruction; not third-party. Both embed three.js (MIT, license
  header retained in-file).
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
  as a separate subprocess in `scrcpy/`: scrcpy Apache-2.0; bundled adb is Android platform-tools 37.0.4, Apache-2.0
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

## 1.0.4 additions (materials checked one by one, RESEARCH_104_PLATFORM.md)

- **ReaStream native receiver**: own implementation from the
  publicly documented wire-format facts (spec attributed to
  1014.org / Justin Frankel, Cockos: UDP 58710, MRSR/mRSR,
  47-byte header, planar f32). Clean-license references checked:
  tluijken/scythe (MIT OR Apache-2.0), niusounds/dart_reastream
  (MIT). No Cockos code/binary bundled or copied; "ReaStream"
  used nominatively. The official VST host (user's own ReaPlugs
  DLL) remains available.
- **LIVE Goal endpoints**: payload facts only from
  HadesVks/Projecto-9x (MIT) — webcast/goal/commit|pin|get
  shapes. None of that repo's multi-account/stealth code or
  behaviour is used; AdiStudio acts only on the user's own
  account/session, stored locally.
- **Mid-live title**: endpoint fact from PedroZamecki/streamerz
  (MIT) — POST webcast/room/update_room/ {title, room_id}.
  Live acceptance unverified until tested on the user's LIVE.
- **LIVE Studio panel handoff**: protocol facts from
  dannguyen9x/tiktok-live-studio-mcp (MIT) — localhost Stream
  Deck Socket.IO channel (subprotocol streamdeck_ttls_v1,
  join_room/action_emit, code 0/-1). Own minimal WebSocket +
  Socket.IO client; no code copied. Panels open in the user's
  own official LIVE Studio; no session leaves the PC.
- **Signing**: no signer added. X-Bogus/X-Gnarly ports are
  deobfuscation-derived and were not copied; the session is
  never sent to a third-party signer. Only the user's own
  session msToken/verifyFp are attached, only to TikTok hosts.

## 1.0.4 additions

- No new third-party dependencies. Bilingual UI strings, Memory
  Guard, verified updater (own SHA-256 implementation), bindable
  hotkeys, auto-trim, capture-card detection and broadcast-loudness
  makeup are AdiStudio's own Rust code. Bundled adb version aligned
  everywhere as Android platform-tools 37.0.4 (see
  `scrcpy/NOTICE-AdiStudio.txt`).

## 1.0.6 additions

- **aes-gcm** (RustCrypto, MIT OR Apache-2.0) and **base64**
  (MIT OR Apache-2.0): decrypt the user's own Chromium browser
  cookie values locally for Login Otomatis dari Browser.
- QR login flow facts (endpoint/field names) observed from public
  open-source references; no code copied.

## 1.0.9 additions

- **idevice** =0.1.68 (Jackson Coxson, MIT): pure-Rust iOS services
  client used for iPhone USB CoreDevice display stream (usbmux,
  pairing, tunnel, RSD, displayservice, RTP/HEVC depacketizer).
  Copyright (c) Jackson Coxson. Permission is hereby granted, free
  of charge, to any person obtaining a copy of this software and
  associated documentation files, to deal in the Software without
  restriction, including without limitation the rights to use,
  copy, modify, merge, publish, distribute, sublicense, and/or sell
  copies of the Software, subject to including this notice.
  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND.
- **tokio** (MIT), **uuid** (MIT OR Apache-2.0), **futures**
  (MIT OR Apache-2.0), **jktcp** (MIT), **plist** (MIT) and their
  transitive dependencies (all MIT/Apache-2.0/BSD/ISC/Zlib/CC0/
  Unicode; audited 2026-12-26, no copyleft-required packages).
- Apple Mobile Device Service / Apple Devices is user-installed
  Apple software; AdiStudio does not bundle Apple binaries.

## 1.0.22 additions

- **symphonia** 0.5 (MPL-2.0): MP3 decoding for the natural
  Indonesian neural voice audio.
- Chat/gift/like/share event technique (Euler Stream signing with
  room id only, displayText follow/share split, like aggregation)
  learned from **klucilla/teddytravolta** (MIT, Copyright (c) 2026
  klucilla) and its tiktok-live-connector dependency; AdiStudio's
  implementation is its own Rust code. The account session is never
  sent to the signing service.
- Natural voice uses Microsoft Edge Read Aloud neural voices
  (id-ID-ArdiNeural / id-ID-GadisNeural) via its unofficial service
  endpoint, free without an API key; it can change or refuse, and
  AdiStudio falls back to local TTS. No commercial license is
  claimed for that service.

## 1.0.23 additions

- **Face Cap head model** by bannaflak (https://www.bannaflak.com/face-cap),
  as distributed in the three.js examples (facecap.glb); MIT license
  confirmed by the model owner for redistribution. The model is used
  inside Ximena's own ai-host-manusia.html head page (embedded at her
  instruction, rendered via the isolated browser); AdiStudio ships no
  separate native head mesh. Copyright remains with the author;
  MIT permission notice: permission is hereby granted, free of
  charge, to any person obtaining a copy, to use, copy, modify,
  merge, publish, distribute, sublicense, and/or sell copies,
  subject to including this notice; provided "as is" without
  warranty.
