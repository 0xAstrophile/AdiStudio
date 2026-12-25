# AdiStudio 1.0.0

Lightweight native Rust live studio for Windows 10/11 x64 — built for
low-spec laptops. UI/core native Rust, no Electron. Browser Source is
the one explicit tradeoff: JS widgets render with system Microsoft
Edge in an isolated module.

## What's inside

- Scenes/sources: Landscape 1280x720 and Portrait 720x1280, Studio
  Mode Preview/Program, Cut/Fade transitions, drag/resize/layer/lock,
  crop/flip/fit/fill, brightness/contrast/saturation/opacity,
  chroma key, .cube LUT, source groups, nested scenes
- Display/Window/Game Capture, camera, color/text/image/slideshow,
  Media (H.264+AAC MP4, play/pause/loop/seek, audio in mix),
  Mobile Cast (local RTMP ingest from phone), Browser Source (Edge)
- Double Layout preview + dual simultaneous output (landscape +
  portrait encode/record, optional second stream)
- Audio mixer: mic + desktop loopback + per-app capture (Windows 11),
  live VU, gain/mute in real mix, 4-pad WAV soundboard
- Recording MP4 H.264+AAC; streaming RTMP/RTMPS; Pause LIVE (local)
- Sign In (QR/browser session, own account), Account/switch/logout,
  Manage Broadcast title/category/topic + create LIVE room, Boost
  status, Live Feed chat/gifts/follows/likes/viewers, chat input,
  Alert Box, Viewer Wishes, pop-out window
- Virtual Camera (Windows 11; installer registers COM DLL with admin
  approval once)

Unofficial-client warning: platform features use unofficial endpoints
for your own account. The platform may restrict unofficial clients or
accounts; AdiStudio never claims this is safe. LIVE/Boost eligibility
and payment are decided by the platform and cannot be bypassed.
AdiStudio is not affiliated with TikTok or ByteDance.

## Install

Run `AdiStudio-Setup.exe` (per-user; virtual camera registration asks
for admin approval once). Unsigned installer: SmartScreen may warn.

SHA256 (AdiStudio-Setup.exe):
`071bc736a449db1799d43c7ae053683f4e2ccaded2cbdbd243dbe57fd8570462`
Size: 4,708,489 bytes.

Recommended on low-spec laptops: 720p30, 2500-4500 kbps video.
Dual output doubles encode load; use it when the laptop can keep up.
