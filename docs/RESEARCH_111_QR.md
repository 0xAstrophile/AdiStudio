# QR login research (2026-12-26, user request: proven GitHub implementations)

## Sources checked (interface facts only; no code copied)
1. Hexer-7/Tiktok-export-sessionid-from-url (get_sessionid.py) — the
   only direct passport QR implementation found. No license file
   visible in repo => interface facts only, no copying. Shape:
   - POST www.tiktok.com/passport/web/get_qrcode/?next=https://www.tiktok.com&aid=1459 (bare, no body/params beyond next+aid)
   - passport_csrf_token from get_qrcode Set-Cookie; ttwid from GET www.tiktok.com/login/qrcode afterwards
   - GET web-va.tiktok.com/passport/web/check_qrconnect/?next=<encoded>&token=..&aid=1459
   - Headers on check: Firefox 129 UA, Accept: application/json, text/javascript,
     Content-Type: application/x-www-form-urlencoded, Cookie: ttwid+passport_csrf_token only,
     x-tt-passport-csrf-token header
   - Poll: immediate first check, then sleep 0.7s; on expired, regenerate
   - Extra shorten-URL step is only for typing the URL on a phone; not needed for QR scan.
2. dev-okinawa/twitcher docs/algorithms/tiktok-login.md (recent, detailed,
   production QR state machine; license not verified => facts only):
   - Proven path is a REAL VISIBLE Chrome window opening tiktok.com/login/qrcode;
     headless/hidden never confirms. Page itself polls check_qrconnect.
   - data.qrcode base64 PNG is the real code; QR valid ~60s.
   - error_code 7 = rate limit: WAIT, do not reload/regenerate QR while limited.
   - Poll 1s for sessionid/confirmed.
3. levyxdev/douyin-cli issue (2026-12-16): same headed-Chrome pattern for Douyin;
   get_qrcode then page polls check_qrconnect; QR 60s.
4. Official TikTok Login Kit QR (open.tiktokapis.com/v2/oauth/get_qrcode) needs a
   registered developer app client_key/secret + scopes; yields an OAuth code for
   that app, NOT a web session for LIVE Studio. Not applicable.

## Comparison vs AdiStudio 1.0.10
Same: hosts, paths, next+aid=1459, token param, cookie-only check, CSRF header,
0.7s cadence, ttwid order. Different (fixed in 1.0.11): we sent Chrome UA,
Accept */*, no Content-Type on check, and slept 700ms before first poll.
Also we auto-refreshed QR every 55s and kept polling during error_code 7,
which twitcher explicitly warns extends the rate limit.

## Adopted in 1.0.11 (own code)
- QR requests use Firefox UA + JSON Accept + form Content-Type (qr_base_headers).
- First poll immediate, then 0.7s.
- error_code 7: escalating backoff (7s→14s→28s→30s cap), stop after 8 limited
  polls with cooldown guidance instead of regenerating QRs.
- Status shows diag: cookie names only, passport_csrf_token issued or not,
  hosts, aid. Decisive next screenshot: csrf TIDAK = platform never bound
  token for this IP/account (cooldown/risk); csrf ya + error 7 = attempt cooldown.
- Main path remains Login Otomatis / Buka TikTok di Browser + Tunggu Otomatis,
  which matches the proven real-browser pattern (browser does QR login,
  AdiStudio imports the session locally with consent).

## Honest status
No high-star, actively-maintained, clean-license direct passport-QR library
exists; Hexer-7 is small/unlicensed, twitcher proves the browser-mediated
pattern. QR confirm in AdiStudio is STILL unproven until a successful scan
on Ximena's laptop after a cooldown. Repeated attempts today (server x2,
laptop x2+) plausibly triggered an account/IP attempt cooldown.
