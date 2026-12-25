# AdiStudio 1.0.2

Gap-closing release toward the reference studio. Not claimed 100%
exact; see AUDIT.md for the honest per-item checklist
(PERSIS TERBUKTI / ADA TAPI BEDA / HANYA LAPTOP-AKUN).

New in 1.0.2:
- Face AR (built-in detection, no model download): Glow / Glasses /
  Sticker / Elongate following the face
- Pro-audio expert chain (gain/gate/3-band EQ/compressor/limiter)
  + sidechain ducking; ReaStream-style DAW UDP receiver
- Web Remote/API (token-protected, phone browser) and local
  sandboxed Plugins with example clock overlay
- Replay Buffer (save last clip), Auto-Scene Switcher
- Multi-track MKV recording (mix/mic/desktop/extras);
  MP4/MKV/FLV recording formats
- TTS read-aloud (Windows SAPI), pin comment + viewer list
- Chatbox CSS presets (Comic Pop/Royal Gold/Signal HUD) +
  Counter & Timer source
- Import OBS / Streamlabs / .ttls scene collections
- Mobile cast launchers (scrcpy / AirPlay if installed),
  guest RTMP feed, YouTube double stream
- Media Foundation hardware encoder (NVENC/QSV/AMF) with
  OpenH264 fallback; browser-source page audio into the mixer

Honest limits: ReaStream packet format is not publicly documented
by Cockos (own UDP receiver, DAW compatibility unproven); AirPlay
receivers are GPL and never bundled; platform multi-guest invite,
native Boost purchase, official Viewer Wishes gift bar and
mid-live metadata have no verified lawful endpoint (see
RESEARCH_102.md); hardware-encoder/1080p60 realtime and all
account/LIVE behavior still need verification on the target
laptop/account.

Unofficial-client warning unchanged: platform features use
unofficial endpoints for your own account only; the platform may
restrict unofficial clients or accounts. AdiStudio is not
affiliated with TikTok/ByteDance.

SHA256 (AdiStudio-Setup.exe):
`e4f71d5a109fa6a686795f6f3a6e5d74cfe27ffafbdfca5d4bbe54da93d4e91b`
Size: 4,912,022 bytes.
