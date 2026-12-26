AdiStudio 1.0.11 — native Rust live studio for Windows (no Electron/WebView)

Fixes from real-laptop evidence (2026-12-26):
- In-app updater: the installer download no longer goes through the
  8 MiB platform-JSON response cap that made every update fail with
  "Platform response too large" (installer is ~18.6 MiB). It now
  streams to a .part file under a 64 MiB cap, hashing SHA256 while
  downloading; SHA256SUMS.txt has its own 64 KiB cap, release JSON
  keeps the 8 MiB cap. Mismatch/over-cap/truncation deletes the
  partial file and refuses. NOTE: 1.0.9/1.0.10 updaters are broken
  by this bug, so install 1.0.11 manually once; updates work after.
- Login Otomatis dari Browser: cookie databases are now opened with
  Windows file sharing (FILE_SHARE_READ|WRITE|DELETE) instead of
  copied, so locked Brave profiles (os error 32 while Brave is open)
  can be read. Scan status is summarized by counts instead of a
  20-profile wall; app-bound v20 profiles are still reported honestly.
- QR login: header shape matched to proven GitHub implementations
  (Firefox UA, JSON Accept, form Content-Type), first poll immediate
  then 0.7s, error_code 7 now backs off hard and stops instead of
  regenerating QRs (which extends the platform rate limit), and the
  status shows diagnostics (cookie names only, whether
  passport_csrf_token was issued, hosts). See RESEARCH_111_QR.md.
  QR confirm is still NOT proven: repeated attempts can trigger a
  platform cooldown; wait several minutes between tries. The proven
  path is browser login + automatic import.

97 tests passed.

Honest limits: unofficial client, own account only,
account-restriction risk; QR confirm, automatic browser login, and
iPhone USB still need proof on your laptop/iPhone; 100%
exact-match not claimed yet.
