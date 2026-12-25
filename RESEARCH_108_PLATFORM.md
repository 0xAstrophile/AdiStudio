# AdiStudio — Research 1.0.8: fresh deep research, 5 platform gaps

Date: 2026-12-26 (WIB). Research only; no app code modified.
Read first: `RESEARCH_104_PLATFORM.md`, `GAP_TABLE.md`.
Constraints applied throughout: Ximena's own account only; unofficial is
acceptable only if not illegal; session stays local, never sent to
third-party signers/services; no eligibility/paywall bypass; payment only
on an official TikTok surface with her confirmation; no copying
GPL/AGPL/no-license code (endpoint/interface *facts* from clean-license
sources are distinguished from code).

Method (fresh, 2026-12-26): GitHub API repository search (unauthenticated;
totals recorded below), raw README/LICENSE fetches from candidate repos,
one shallow clone inspected locally (`jkcoxson/idevice`, MIT), and web
search for official help pages and endpoint strings. GitHub *code* search
requires auth and was not available in this session; endpoint-string web
searches were used instead, on top of the code-search results already in
RESEARCH_104. Absence claims below therefore read "no public clean-license
implementation/contract found", not "proven impossible".

## Summary

| # | Target | Verdict 1.0.8 | Change vs 1.0.4 |
|---|---|---|---|
| 1 | Boost/Promote purchase native desktop | **Not implementable** lawfully; official web + LIVE Studio panel handoffs only | Unchanged, re-confirmed |
| 2 | Viewer Wishes official gift-bar publish | **Not implementable** native; read-only event + panel handoff only | Unchanged, re-confirmed |
| 3 | Multi-guest/co-host invite native | **Partial candidate only**: invite/permit endpoint names now evidenced, but guest media (RTC) has no clean path, so native feature still **not completable** | New endpoint evidence; verdict unchanged |
| 4 | iPhone USB screen capture on Windows | **Implementable now** via Rust `idevice` (MIT) CoreDevice display stream (iOS 17.4+); QuickTime-protocol route exists but driver/GPL-component problems | **New: gap closable** (was "different/proprietary") |
| 5 | Signing-protected write endpoints, clean-room signer | **No clean-room signer exists**; lawful path remains signing by TikTok's own script in the user's local browser context | Unchanged, fresh repos checked |

---

## 1. Boost/Promote purchase from desktop, own account — NOT implementable native

Fresh evidence:

- GitHub repository search 2026-12-26: `tiktok promote live boost` = **0**,
  `tiktok live promote api` = **0**. Web search for
  `"promote/order" OR "live_promote" OR "promote/web"` surfaced only
  official help/marketing pages and fake-engagement panels — no purchase
  contract, no clean-license client.
- Official surfaces (the only lawful payment paths):
  - Web: `https://www.tiktok.com/promote/web/main` (per TikTok help as
    quoted in multiple Dec-2026 guides, e.g.
    https://heymark.ai/en/solutions/promote-tiktok-video/ and
    https://www.postreadygo.com/blog/how-to-promote-a-tiktok-video).
    Eligibility: 18+, and **1,000 followers to promote a LIVE**; pay there.
  - In-app / LIVE Studio Promote panel; locally triggerable via the
    verified Stream Deck localhost channel (see §3 handoff):
    `dannguyen9x/tiktok-live-studio-mcp`, **MIT** (license re-verified via
    GitHub API 2026-12-26; pushed 2026-08-08), action enum includes
    `promote`, parameterless, LIVE Studio returns `-1` when
    account/state/eligibility does not permit —
    https://github.com/dannguyen9x/tiktok-live-studio-mcp
- Official Marketing API is **not** an equivalent: Spark Ads
  (`https://business-api.tiktok.com/portal/docs/create-spark-ads/v1.3`)
  boosts organic *posts* for a reviewed advertiser app/ad account; it is
  not the creator Promote LIVE order, and requires developer+app review
  and advertiser authorization. Not a desktop-native Boost purchase for
  her creator account, and building it would change the product, not
  close the gap.
- Third-party "boost" sellers/panels and TikTool/TikUltra-style services:
  rejected (fake engagement and/or session/credentials to a third party;
  none sells a lawful Promote order anyway).

Conclusion: keep the two handoffs (official Promote web with payment
confirmation on TikTok's surface; LIVE Studio panel trigger). Native
in-app purchase remains **different**, honestly labelled. No sketch,
because no lawful endpoint/lib exists to sketch from.

## 2. Viewer Wishes official gift-bar publish — NOT implementable native

Fresh evidence:

- GitHub repository search: `tiktok viewer wishes` = **0**,
  `tiktok viewer_picks` = **0**, `tiktok live goal webcast` = **0**.
  Endpoint-string web search (`"viewer_picks/create" OR
  "viewer_picks/start"`) found **no write endpoint** in any public
  source.
- What exists publicly is the **read** side only:
  `WebcastViewerPicksUpdateMessage` / `ViewerPicksInfo`
  (`viewer_picks_id`, `gift_pick_list`, `status`, `round_duration_sec`,
  `start_time_ms`, `end_time_ms`, `display_mode`, `scene`, auto-restart
  flags) — https://ttl.docs.isaackogan.com/events/room-and-display/ and
  schema index https://ttlc.docs.isaackogan.com/schema/ . Note: those
  isaackogan projects are AGPL-3.0 (per RESEARCH_104) — schema *facts*
  for display of her own room's event are fine to note; do not copy code.
  Paid read APIs expose the same event (`viewerPicks` in
  https://gapi.live/docs) — third-party, rejected, and still read-only.
- Official publish flow is inside TikTok LIVE Studio only: Tools >
  Viewer Wishes, configure 2–6 wishes each bound to a distinct Gift
  before going LIVE, then **Start now** once LIVE; vertical gift bar for
  gaming/landscape, horizontal for supported portrait Group LIVE —
  https://www.tiktok.com/live/studio/help/article/Boost-viewer-engagement/Viewer-Wishes-Let-viewers-support-the-content-they-want-to-see?lang=en
- Local handoff exists and is clean: Stream Deck action `viewer-wishes`
  (parameterless panel trigger, MIT source above). It opens the official
  panel; choosing gifts and pressing Start now stays in LIVE Studio,
  under her session, with TikTok's own eligibility checks.

Conclusion: native publish/start/stop of the official gift bar remains
**different**. AdiStudio's local standings overlay from real gift events
+ panel handoff is the lawful maximum today. (Neighbouring LIVE Goal
official publish was already implemented in 1.0.4; unchanged.)

## 3. Multi-guest / co-host invite native — endpoint candidate, feature NOT completable

Fresh evidence, two halves that must not be conflated:

**(a) Signalling endpoint names now have public evidence.**
A search snippet from TikTok's own public web bundle (douyinstatic CDN,
`lf6-cdn-tos.douyinstatic.com`) shows the official web client calling:

- `/webcast/linkmic_audience/permit/` (GET; parameters include `room_id`,
  `to_user_id`)
- `/webcast/linkmic_audience/prepare_apply_permit/`
- `/webcast/linkmic_audience/invite/` and `.../invite_friend/`
  (chosen by an `invite_type` condition)

Provenance caveat: this is interface-fact evidence from a search index
snippet of TikTok's proprietary bundle. Do **not** fetch/decompile/copy
that bundle. Endpoint names + the two permit parameter names are the
entire usable fact set; full parameter lists, signing requirements, and
response shapes are **unknown and unproven**. GitHub repository search
still finds nothing clean: `tiktok linkmic` = **0**, `tiktok cohost live`
= 1 unrelated planner (no license), `tiktok multi guest live` = 1
unrelated (no license). Read-side schema facts:
`WebcastLinkMicMethod` / `WebcastLinkMessage` / `WebcastLinkLayerMessage`
(`LINKER_INVITE/APPLY/PERMIT/KICK_OUT/...`, `channel_id`, `rtc_room_id`,
`access_key`, `rtc_ext_info`) —
https://ttl.docs.isaackogan.com/events/battles-and-cohosting/ (AGPL
project; facts only, no code). TikUltra's
`POST /v1/account/live/cohost` (https://glama.ai/mcp/connectors/com.tikultra.mcp/tik-ultra-tik-tok-and-tik-tok-shop-public-data-mcp/tools/tikultra_account_live_cohost)
is a paid third-party connected-account service — rejected under the
session-stays-local rule.

**(b) Guest media has no clean path — this is the real blocker.**
Even a successful invite/permit only creates the link-mic session. The
guest's audio/video arrives over ByteDance's RTC (the schema's
`rtc_app_id`/`access_key`/`rtc_join_channel` fields); there is no
open, clean-license client for that RTC, and the official SDK is
proprietary. Without it AdiStudio cannot render/hear the guest, so the
feature cannot be completed natively regardless of signalling.

Lawful complete path today: Stream Deck panel triggers `co-host` /
`multi-guest` in official LIVE Studio (MIT source in §1;
`ws://127.0.0.1:<discovered-port>`, Socket.IO `/socket.io/`, subprotocol
`streamdeck_ttls_v1`, `stream_deck/join_room` +
`stream_deck/action_emit`, verified by its author against LIVE Studio
1.33.2; `-1` = not permitted). Guest selection, invite, RTC, layout all
stay in the official app under her session.

Optional experiment (only if Ximena wants it, own LIVE, own account):
test `linkmic_audience/permit/` + `invite/` from her own logged-in
tiktok.com browser context (TikTok's script signs; session local; see
§5), with a consenting guest, and record exact responses. Success would
prove signalling only — it would **not** close the gap without RTC, and
must not be labelled as multi-guest support. Account-restriction risk of
unofficial writes applies and must be stated before any test.

## 4. iPhone USB screen capture on Windows — IMPLEMENTABLE NOW (CoreDevice route)

This is the one verdict that changes. Two distinct protocols exist;
only the first is recommended.

### 4a. Recommended: CoreDevice display stream via Rust `idevice` (MIT), iOS 17.4+

- `jkcoxson/idevice` — **pure Rust, MIT** (README license line and
  `idevice/Cargo.toml` `license = "MIT"` verified from source,
  2026-12-26 shallow clone). Interfaces with lockdownd, usbmuxd and RSD.
  https://github.com/jkcoxson/idevice
- It already implements the screen stream: Cargo feature
  `display_stream = ["core_device", "rsd", ...]`;
  `DisplayServiceClient` for `com.apple.coredevice.displayservice`
  ("the service Xcode's DeviceHub uses to stream a device's display"):
  RemoteXPC control plane (`getmediasupportinfo`,
  `getmediastreamserverstatus`, `startvideooutput`, `stopmediastream`),
  AVConference-style `negotiatorOffer`, then **plaintext RTP/HEVC**
  (dynamic payload type 100, RFC 7798 depacketization included,
  Annex-B reassembly) to a receiver UDP address we provide; audio
  stream started first on the same `clientSessionID`. A working tool
  example exists in-repo (`tools/src/coredevice_stream.rs`,
  `screencapture` subcommand).
- Windows feasibility: usbmux is reached at `127.0.0.1:27015`
  (`UsbmuxdAddr::DEFAULT_PORT = 27015`, Windows-specific code present),
  i.e. through **Apple Mobile Device Service**, which the user installs
  herself via Apple Devices/iTunes — AdiStudio must not bundle Apple
  binaries. Pairing/"Trust This Computer" and **Developer Mode** on the
  iPhone are required (consistent across all CoreDevice tools below).
- Independent Windows evidence that this protocol works end-to-end on
  Windows today:
  - `Cristiant2608/MirrOS` — MIT app, Windows 10/11 x64 build, iOS
    17.4–27, USB + Wi-Fi, 60 FPS HEVC + audio + HID, "powered by
    pymobiledevice3 and Apple CoreDevice services", requires Developer
    Mode + Apple Mobile Device Service on Windows.
    https://github.com/Cristiant2608/MirrOS — **but** its engine is
    pymobiledevice3 (**GPL-3.0**): evidence only, do not bundle/copy.
  - `BieleckiLtd/IosScreenCaptureTool` — MIT C# app (GitHub API:
    pushed 2026-12-19), Windows USB mirror up to 60 fps, iTunes drivers
    + Developer Mode; downloads Python + pymobiledevice3 (GPL-3.0) at
    first run. Evidence only, same GPL caveat.
    https://github.com/BieleckiLtd/IosScreenCaptureTool
  - `devicelink/ios-rs` — MIT Rust, usbmux/lockdownd/CDTunnel/RSD stack
    with Windows MSVC binaries; no display service yet. Useful
    cross-check/fallback for the tunnel layer.
    https://github.com/devicelink/ios-rs

Implementation sketch (AdiStudio, native Rust, no GPL/AGPL code):

1. Pin `idevice` to an exact version (author warns: breaking changes at
   every point release until 0.2.0). Features: `usbmuxd`,
   `core_device_proxy`, `tunnel_tcp_stack`, `display_stream`
   (+ `screenshotr` if a stills fallback is wanted). Keep MIT notice.
2. Preflight UI with honest errors: Apple Mobile Device Service present
   (TCP 27015 reachable) → device listed via usbmux → pairing/trust →
   Developer Mode check → iOS ≥ 17.4 check. Each failure shows the exact
   fix (install Apple Devices, tap Trust, enable Developer Mode,
   update iOS or use AirPlay/RTMP alternative). No silent fallback.
3. Bring up CoreDeviceProxy tunnel + RSD handshake (in-process userspace
   TCP stack from the crate; no admin, no TUN driver, no extra daemon).
4. `DisplayServiceClient::connect_rsd`, `get_media_support_info`,
   bind two UDP receivers on the tunnel adapter, start audio then video
   offers (`build_screen_audio_offer` / `build_screen_video_offer`,
   `clientSupportedFeatures = 140` per the in-repo example), receive
   RTP/HEVC, depacketize with the crate's HEVC module.
5. Decode HEVC via the existing Media Foundation path; if the laptop
   lacks an HEVC decoder (MF HEVC may need the paid/free HEVC extension
   or HW support), surface that honestly and offer the screenshot-rate
   fallback or AirPlay receiver instead of a black source. Audio:
   decode the negotiated audio stream into the existing mixer as the
   phone source (exact codec to confirm on-device; MirrOS reports
   AAC-ELD — treat as unproven until tested).
6. Source lifecycle: rotation/resolution from stream config, reconnect
   on unplug/replug, `stopmediastream` on source removal, frame
   timestamps into the compositor like other capture sources.
7. Prove on Ximena's laptop + her iPhone before claiming it: fps,
   latency, RAM/CPU on the low-spec laptop, HEVC decode path, audio
   sync, 30-min stability. Until then: "implemented, unproven".

Limits to state in UI/docs: iOS 17.4+ only on this route (17.0–17.3 and
older need the QuickTime route or AirPlay); Developer Mode + Trust
required; Apple Mobile Device Service must be user-installed; HEVC
decode capability varies by laptop.

### 4b. Not recommended: QuickTime USB protocol (pre-CoreDevice iOS)

- `danielpaulus/quicktime_video_hack` — **MIT**, Go, protocol documented
  (`doc/technical_documentation.md`): hidden QuickTime USB configuration
  (subclass `0x2A`, vendor control request `0x40/0x52`, index `0x02` to
  enable), bulk AV endpoints, raw H.264 + 48 kHz PCM. Author explicitly
  abandoned Windows ("Did not find a way to do it"); macOS/Linux only.
  https://github.com/danielpaulus/quicktime_video_hack
- `chotgpt/quicktime_video_hack_windows` — **MIT** C++ reimplementation
  for Windows (LICENSE verified; pushed 2026-03-05), core lib
  `ios_line_cast_screen` + Qt/FFmpeg/SDL example. **Blockers for
  AdiStudio:** it ships a *modified usbmuxd* listening on port 37015 —
  usbmuxd daemon is **GPL-2.0/GPL-3.0**, so that component cannot be
  bundled/copied under our rules — and it requires installing a
  libusb0/filter driver that its own README warns conflicts with
  Apple's official driver (breaks iTunes/Apple Devices pairing on her
  laptop; driver install needs admin and is a support hazard).
  https://github.com/chotgpt/quicktime_video_hack_windows
- A clean-room Rust QuickTime client from the MIT protocol doc +
  libusb (LGPL-2.1; dynamic linking / separate DLL with notices) is
  *possible* but is a multi-week USB-driver project with the same
  Apple-driver conflict on Windows. Not worth it unless Ximena's iPhone
  is stuck below iOS 17.4 — ask her iOS version first.

### 4c. License map for the whole iOS-USB area (checked 2026-12-26)

| Component | License | Use in AdiStudio |
|---|---|---|
| `jkcoxson/idevice` (Rust) | MIT | ✅ depend, pin version, keep notice |
| `devicelink/ios-rs` (Rust) | MIT | ✅ reference/fallback |
| `danielpaulus/go-ios` | MIT | ⚠️ screenshot/automation only, no video stream; not needed |
| `danielpaulus/quicktime_video_hack` | MIT | ✅ protocol doc reference for 4b only |
| `chotgpt/quicktime_video_hack_windows` | MIT (own code) | ⚠️ evidence; its modified usbmuxd + driver route rejected |
| `Cristiant2608/MirrOS`, `BieleckiLtd/IosScreenCaptureTool` | MIT (own code) | ⚠️ evidence only; both depend on GPL pymobiledevice3 |
| libimobiledevice / libusbmuxd / libplist (C) | LGPL-2.1 | ⚠️ usable only with LGPL compliance (dynamic link, notices, relink); unnecessary if `idevice` works |
| usbmuxd daemon | GPL-2.0/GPL-3.0 | ❌ do not bundle/copy; use Apple's user-installed service |
| `doronz88/pymobiledevice3` | GPL-3.0 | ❌ do not bundle/copy |
| `iDescriptor/iDescriptor` (Rust/Qt) | AGPL-3.0 | ❌ do not copy |
| GPL Windows mirroring apps (e.g. `RayrenSX/iPhoneMirror`, `kelvindaniyar/iphone-link`, both GPL-3.0) | GPL-3.0 | ❌ evidence of feasibility only |

Sources: https://libimobiledevice.org/ (LGPL-2.1 downloads),
https://github.com/libimobiledevice/usbmuxd (GPL-2.0 per GitHub API),
https://github.com/libimobiledevice/libusbmuxd (LGPL-2.1 per GitHub API),
repo searches recorded in §4a/4b.

## 5. Signing-protected write endpoints: clean-room signer — DOES NOT EXIST

Fresh repository search 2026-12-26 (`tiktok X-Gnarly signer` = 4,
`tiktok X-Bogus signer` = 3) plus web search; every candidate fails the
clean-room test:

| Repo | License | Why rejected |
|---|---|---|
| `justbeluga/tiktok-web-reverse-engineering` | MIT (verified) | Headless-browser signer running TikTok's own SDK; README advertises paid "SIGNATURE 5.2.0 … $400" — provenance/completeness of the free code unproven; not clean-room |
| `haig233/tiktok-xgnarly-decoded` | MIT (GitHub API) | Self-described "**Full reverse-engineering** of TikTok's X-Gnarly (webmssdk 5.1.3-ZTCA)"; a deobfuscation port, and already behind current SDK |
| `DudeGeorgesTG/tiktok-web-signer` | **none** | "Reverse-engineered … SDK 5.3.2"; no license = no copying |
| `RUSOCIAL-SU/TiktokWebSigner` | GPL-3.0 | Copyleft + RE port; rejected |
| `spleenish/tiktok-api` | none found | RE overview incl. mobile X-Argus/X-Gorgon; no license |
| `iqbalmh18/tiktok-signer` | MIT | Android header RE (Argus/Gorgon/Ladon); mobile surface, still a deobfuscation port, not clean-room |
| `carcabot/tiktok-signature` | none | Headless browser injecting TikTok's SDK; third-party-hosting model rejected |

This confirms RESEARCH_104 §3: all working signers are ports of
deobfuscating/tracing TikTok's proprietary webmssdk, or they execute
that bundle. `msToken` remains server-issued and not locally computable.
Adopting any of them would break the clean-room/no-copy rule and create
a maintenance treadmill against SDK rotation (5.1.3 → 5.3.2 already).

Lawful working pattern (already AdiStudio's direction; sketch for any
future write endpoint, e.g. the §3 experiment):

1. Run the request **inside the user's own logged-in tiktok.com page
   context** on her laptop (her browser/extension/CDP session), so
   TikTok's own script produces X-Bogus/X-Gnarly/msToken. Session
   cookies never leave the machine; no third-party signer is contacted.
2. AdiStudio sends only the intent (endpoint + parameters for her own
   room/account) to that local context and reads the JSON result;
   display TikTok's exact status/error, never fake success.
3. Per-endpoint honesty: unsigned/cookie-only endpoints that already
   work (e.g. LIVE Goal `webcast/goal/commit|pin|get` from 1.0.4) stay
   direct; anything TikTok refuses stays refused in the UI.
4. State the ToS/account-restriction risk for unofficial writes before
   first use, per Ximena's accepted-risk rule; own account only, human
   rate, no automation loops.

## Recommended next steps (for parent/Ximena decision)

1. **iPhone USB (only closable gap):** ask Ximena's iPhone model + iOS
   version. If ≥ 17.4, implement §4a behind the existing Cast iPhone USB
   popup, then laptop-proof it (HEVC decode on her laptop is the main
   unknown). If < 17.4, keep AirPlay/RTMP and revisit 4b only on request.
2. Boost / Viewer Wishes / multi-guest: keep official handoffs; update
   GAP_TABLE wording only if desired — statuses stay **different**.
3. Optional §3 signalling experiment only with explicit go-ahead and
   risk statement; it cannot close the multi-guest gap without RTC.
4. Signer: no action; keep local-browser-context signing pattern.
