AdiStudio 1.0.7 — native Rust live studio for Windows (no Electron/WebView)

Exactness phase vs the reference workspace (clean-room):
- Top quick bar: Camera & Devices, Audio, LIVE Widgets, Remote,
  Extension Hub, Tutorial, Docs.
- Extension Hub dialog with real component status (bundled scrcpy,
  cameras/capture cards, Face AR model, browser engine, plugins,
  AirPlay receiver + Bonjour, virtual camera). Nothing downloads
  silently, no restart needed.
- Camera & Devices dialog + five separate phone popups: Android
  USB, Android Wi-Fi, Direct USB Webcam (Android 14+, lens /
  rotation / phone mic), iPhone USB (honest proprietary limit +
  Mobile Cast RTMP alternative), iPhone AirPlay (Bonjour check +
  Disconnect).
- Live Feed: All/Chat/Gifts/Activity filter, header viewer/like/
  gift counts, "Say something..." chat input, Live Feed Settings
  with per-event alert sounds, custom CSS, TTS blocked users,
  pop-out pin/opacity/click-through/pinned join bar.
- LIVE Diagnostics: 20 recent samples + 360 minute snapshots in
  Self-Test, included in the exported report; CPU/GPU shown as "-"
  when unread, never fake 0%.

Honest limits:
- Unofficial client: account restriction risk is real; your own
  account only, session stays local (DPAPI), never sent to third
  parties. Boost purchase / Viewer Wishes gift bar / multi-guest
  invite stay on official surfaces (no lawful native endpoint);
  iPhone USB mirroring is proprietary; AirPlay receivers are GPL
  and only launched if you installed one yourself.
- Real QR scan, automatic browser login, LIVE chat/gifts, phone
  cast, capture/camera/audio and RAM/CPU must be verified on your
  laptop/account (Tools > Self-Test). 100% exact-match is not
  claimed yet.

Installer: AdiStudio-Setup.exe, 18,175,572 bytes,
SHA256 5b9e04e97a6a509cd854554ea8fffd7be29da2dfb51df6e1e9b0b330d80dba2c
