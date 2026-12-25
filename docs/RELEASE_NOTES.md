AdiStudio 1.0.3 — native Rust live studio for Windows (no Electron/WebView)

New in 1.0.3:
- Face AR now ML: YuNet face detection (MIT model, 230 KB) with
  5-point landmarks via pure-Rust tract inference; classical
  detector remains as fallback. AR follows eyes/nose/mouth.
- Official ReaStream VST host: point AdiStudio at your own
  installed reastream-standalone.dll (ReaPlugs) and it is hosted
  in an isolated helper process into the mixer. No Cockos binary
  is bundled. The UDP receiver remains, honestly labelled.
- scrcpy v5.2 bundled (official unmodified binary + full license
  notices) for Android phone camera/mic cast. Installer is larger
  (~18 MB) because of this and the ML runtime; reference bundles
  scrcpy too.
- Browser Source audio now also captures WebAudio-only pages
  (oscillator/buffer/worklet graphs), not just media elements.
- TTS fallback voice built in when Windows SAPI is unavailable.
- Self-Test / Diagnostics (Tools menu): hardware + account/LIVE
  checklist with pass/fail and a text report export that never
  contains your session or stream key. See LAPTOP_TEST.md.
- Hardware encoder probe shown in Settings > Output.

Honest limits (unchanged, evidence in RESEARCH_103_*.md):
- Unofficial client: account restriction risk is real; your own
  account only, session stays local, never sent to third parties.
- Boost purchase stays on the official Promote surface (no lawful
  native desktop purchase endpoint); eligibility is the platform's.
- Viewer Wishes is local standings from real gift events; the
  official viewer gift bar cannot be started from desktop publicly.
- Signing-protected platform write endpoints may refuse; refusals
  are shown, never faked. Multi-guest invite and mid-live metadata
  update have no verified lawful desktop endpoint.
- Real LIVE/account/hardware behaviour must be verified on your
  laptop (LAPTOP_TEST.md); 100% exact-match is not claimed yet.

Installer: AdiStudio-Setup.exe, 18,040,107 bytes,
SHA256 fb27e2fd88911e925b98c7bcbe535244b935976a1952f3ffa69ed97a286a3963
