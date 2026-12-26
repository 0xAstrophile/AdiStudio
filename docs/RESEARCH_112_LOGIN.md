# Login research (2026-12-26, user: use proven open-source reference)

## What proven sources do (interface facts only, nothing copied)
1. Upstream hayzeedsukacuking/tiktok-studio-lite (GPL-3.0, complete
   source; facts only) + wans-studio reference dissection: login is
   QR / an ISOLATED browser login window for *.tiktok.com; only the
   session cookie is stored (.userdata mimics LIVE Studio AppData).
   The Electron host opens the real TikTok login page in its own
   profile and captures the session from that profile. It does NOT
   read the user's everyday Brave/Chrome profiles, and does NOT
   hand-roll passport QR polling as the main path.
2. dev-okinawa/twitcher (RESEARCH_111_QR.md): real VISIBLE Chrome
   window on tiktok.com/login/qrcode; the page itself polls
   check_qrconnect; headless/hidden never confirms; error_code 7 =
   rate limit, wait, don't regenerate.
3. Chromium app-bound encryption: custom --user-data-dir profiles
   are NOT app-bound (v20) encrypted (Chromium issue tracker
   394919677, fail-safe for portable UDD). Cookies there stay
   v10/DPAPI, readable by the same Windows user. Everyday Brave
   profiles on Ximena's laptop are v20/locked — that is why
   profile import failed there; Edge had no session because she
   never logged in there.

## Adopted in 1.0.12 (own code)
- "Login di Jendela TikTok (QR/Password) + Otomatis": launches
  Edge (then Chrome/Brave) with --user-data-dir=
  %APPDATA%\AdiStudio\login-profile --app=https://www.tiktok.com/login/qrcode
  (visible app window, no extensions). She scans QR with phone or
  switches to password login in that window; TikTok's own page
  does the confirm polling, so no hand-rolled QR rate-limit.
- AdiStudio polls that isolated profile first (shared-read cookie
  DB + WAL replay from 1.0.10/1.0.11), then user browsers, imports
  session locally with consent, verifies account, shows it for
  confirmation before saving DPAPI.
- Fallback if no Chromium browser found: open login/qrcode in
  default browser + poll user profiles (old behavior).

## Honest status
Login still NOT proven until Ximena runs 1.0.12 on her laptop.
Why it should work: same isolated-window pattern as the working
reference, real TikTok page does QR confirm (no error_code 7 from
our polling), custom profile avoids Brave v20 + locked-DB issues,
Edge is always present on Windows.
