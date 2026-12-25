AdiStudio 1.0.4 — native Rust live studio for Windows (no Electron/WebView)

New in 1.0.4:
- ReaStream receiver is now native and DAW-compatible: UDP 58710,
  MRSR packets, identifier matching (default "default", set the
  same identifier in your DAW Send), planar float audio into the
  mixer resampled to 48 kHz with a jitter buffer. Allow AdiStudio
  through Windows Firewall for UDP 58710. MIDI packets are counted,
  not synthesized. The official ReaStream VST host remains.
- LIVE Goal (official goal bar): create/activate, pin, cancel and
  refresh your LIVE Goal from Extras (gift id + target, up to 3
  subgoals on the platform). Unofficial endpoints for your own
  account; the platform may refuse and the refusal is shown.
- Mid-live title update: Manage Broadcast now tries
  room/update_room first and verifies via room/info. Unverified
  until tested on your own LIVE; category/topic remain
  best-effort.
- Official LIVE Studio panels: open Promote, Viewer Wishes,
  Co-host, Multi-Guest or LIVE Goal in your own running TikTok
  LIVE Studio via its localhost Stream Deck channel (Extras).
  Eligibility, payment and guest choice stay in the official app.
- Signing posture documented: no X-Bogus/X-Gnarly signer, session
  never sent to a third-party signer, read paths unsigned with
  only your own session msToken.

Honest limits (evidence in RESEARCH_104_PLATFORM.md / AUDIT.md):
- Unofficial client: account restriction risk is real; your own
  account only, session stays local, never sent to third parties.
- Boost purchase native, Viewer Wishes gift-bar publish native
  and multi-guest invite native still do not exist lawfully on
  desktop; official panel handoff + web handoff are provided.
- Signing-protected platform writes may refuse; LIVE Goal and
  mid-live title acceptance must be verified on your account.
- Real LIVE/account/hardware behaviour must be verified on your
  laptop (LAPTOP_TEST.md); 100% exact-match is not claimed yet.

Installer: AdiStudio-Setup.exe, 18095803 bytes,
SHA256 088bba62ba0f64c29cd1a9bb43bc21841b3904989a4d4ac6815515ba615e98d0
