AdiStudio 1.0.4 — native Rust live studio for Windows (no Electron/WebView core)

New in 1.0.4 (from a static clean-room audit of the reference package):
- Full English / Bahasa Indonesia UI: menus, docks, 9 Settings tabs,
  Welcome/Tutorial; language + UI scale in Settings > General and
  Welcome, persisted; system interface-font picker with Default.
- Memory Guard: RAM/process monitoring, Low Power preview cap
  10 FPS, Eco preview pause, preview scale/cache budgets under RAM
  pressure. Output (record/stream) is never degraded by the guard.
- Bindable hotkeys for 24 actions (click-to-bind, Clear, Reset),
  undo/redo, Web Remote expanded to 12 token-protected actions.
- Auto-adapt: optional preset step-down 1080p60 -> 1080p30 ->
  720p60 -> 720p30 when frames drop while streaming/recording.
- Auto-Trim black borders, capture-card detection with HDMI audio
  hint, broadcast-loudness auto makeup gain.
- Verified updater: Settings > Updates checks GitHub Releases and
  only launches a downloaded installer after its SHA256 matches
  this release's SHA256SUMS.txt. Skip-version supported.
- Soundboard: 12 built-in pads synthesized by AdiStudio itself
  (CC0, no third-party samples); replace any pad with your own file.
- Plugin manifest schema: id/name/version/author/description/
  kind/entry (plugin.json or manifest.json), sandboxed entry.
- Portable zip with the same payload as the Setup installer,
  SHA256SUMS.txt, and PROVENANCE.md. `--bench-encode` CLI for
  honest encode/RSS measurement.

Honest limits (unchanged):
- Unofficial client: account restriction risk is real; your own
  account only, session stays local (DPAPI on Windows), never sent
  to third parties. No request signer is forged.
- Boost purchase, official Viewer Wishes gift bar, platform
  multi-guest invite and mid-live metadata have no lawful desktop
  endpoint; AdiStudio shows the official handoff / honest error,
  never a dummy.
- Real LIVE/account/hardware behaviour (capture, webcam/capture
  card, WASAPI, hardware encoder, RAM/CPU, QR login, chat/gifts,
  dual output, mobile cast) must be verified on your laptop —
  see LAPTOP_TEST.md and Tools > Self-Test. 100% exact-match is
  not claimed yet.

Assets: AdiStudio-Setup.exe, AdiStudio-Portable.zip, SHA256SUMS.txt,
PROVENANCE.md. Verify downloads against SHA256SUMS.txt.
