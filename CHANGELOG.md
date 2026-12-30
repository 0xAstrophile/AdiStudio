# Changelog

Release notes per version live in the GitHub Releases:
https://github.com/0xAstrophile/AdiStudio/releases

## 1.0.56
- Source completeness (Ximena: zip would not build -- missing
  src/ui_panels.rs, compose::downscale_bilinear,
  Engine::latest_output_frame): those files/functions existed
  locally since 1.0.54 but the 1.0.54 source push never landed
  on GitHub main, so a zip of main could not build. This round
  pushes the complete source and verifies a clean
  `cargo build --release` from a fresh copy with no target/.
- Output scaling is bilinear (compose blit, fixed-point
  premultiplied, exact 1:1 fast path) -- text/faces no longer
  nearest-neighbour jagged on viewer phones. Face-detect
  downscale is bilinear too.
- Filter/chroma/rounded-corner path: row-parallel bands, and
  filtered sources earn the second thread at a quarter of the
  plain pixel count (360x640 filtered camera on 2c/4t);
  rounded corners skip distance math outside corner squares.
- Images decode in background (ImageCache, slideshow next
  slide prefetched); now LUT .cube load+parse and slideshow
  folder listing also run on side threads, never compose.
- GPU compositing still not in: CPU parallel + bilinear
  first, judged by the perf monitor numbers on her laptop.

## 1.0.55
- Test voice audible on this PC (Ximena: Rina test silent
  locally): persistent speaker monitor on the default Windows
  output device fed the same samples as the LIVE mix (the old
  PlaySound monitor shared one temp file, back-to-back
  utterances overwrote each other), "Dengar di speaker PC ini"
  toggle default ON, Tes suara / manual test force monitor ON
  + unmute, "Perbaiki speaker" reopens the output device.
  Digital LIVE voice untouched.

## 1.0.54
- Preview compose off the UI thread (own worker, latest-only),
  LIVE/recording preview is the engine output frame downscaled
  bilinear (scene not composed twice), UI responsive while
  LIVE (only video texture throttled ~30 fps adaptive),
  preview panel-sized 640-720px, bilinear blits row-parallel
  capped 2 threads on 4-thread laptops, capture/media buffers
  reused, Face AR detection on a worker, images/slideshow
  decode in background with prefetch, compose/upload/encode
  timing EMA in status bar + Self-Test.
- Bottom dock resizable + scrolls (no clipped panels), window
  maximized fitting 1366x768, toolbar deduped, short audio
  errors with working "Perbaiki", cache_key covers every
  visual source field, main.rs split started (ui_panels.rs).
- Pak Guru AI is Muslim (Assalamualaikum opening, answers
  Islam, religion material per Islam in easy student
  language) with memory: per-viewer thread + rolling summary
  + session topics, follow-ups stay connected.
- Punished (status_code 10018) explained plainly, no retry
  hammering, no bypass; light official path via
  livecenter.tiktok.com Server URL + Stream Key into manual
  RTMP, no heavy LIVE Studio.

## 1.0.53
- Pak Guru AI camera traverse fixed (Ximena: kamera stuck di
  siswa): question frames the student, answer glides to Pak
  Guru, finished returns to the opening framing. The bridge
  now renders the scene on phase change / traverse (headless
  rAF can starve, freezing the canvas while the bubble
  flipped), the stage stays at speaking cadence through the
  whole card + traverse back, WebGL context loss reloads the
  stage once instead of streaming a stuck shot, and the
  invalid comment reaction key that threw in the bridge on
  every comment is gone. Her scene file is untouched.

## 1.0.52
- Master improvement list round (Ryzen 3 3200U / Vega 3):
  absolute-deadline frame pacing for stable 30 fps output,
  governor sheds preview/stage/effects before LIVE frames,
  browser stage base64 no longer copied per frame, compose
  buffer pool + scratch reuse, conversion threads capped on
  4-thread laptops.
- Smart adaptive monitor + Self-Test benchmarks (compose,
  YUV, software encode, JPEG) with honest budgets; software
  encode WARN/FAIL on low-spec is expected, AMF is the path.
- Audio: silent mic treated as absent (no RNNoise), soft
  limiter on the final mix bus, zero steady-state callback
  allocation. RTMP adaptive send policy by queue latency
  with hysteresis; audio/keyframes never shed.
- Scene transitions smoothstep easing, wall-clock delta-time.

## 1.0.51
- TikTok LIVE core engine stream path, AdiStudio native:
  the Setup now has a checked-by-default component
  "TikTok LIVE core engine (AdiStudio native)" that installs
  AdiStudio-LiveCore.exe beside AdiStudio (the portable zip
  ships it too), and Manage Broadcast shows its status with
  a "Check core engine" button. The helper owns the pre-LIVE
  push-endpoint probe (host only, the stream key never
  reaches it), so an unreachable RTMP host is reported
  before Go LIVE instead of hanging the publish; the
  pre-LIVE checklist probe now runs through it. This is
  AdiStudio's own clean-room engine component, never
  ByteDance's proprietary MediaSDK, which is not bundled
  or downloaded. Method 1 (automatic room), Method 2
  (official LIVE Studio + virtual camera) and Method 3
  (manual RTMP) are unchanged, and unchecking the component
  keeps every method working with the previous in-app probe.
- Pak Guru camera no longer sticks on the student during
  the answer card on a low-fps stage. The 1.0.50 bridge
  nudged the page focus per rendered frame with a capped
  dt, so at Ryzen 3 stage fps the student -> teacher
  traverse took longer than the answer (reproduced in a
  real headless browser running the supplied page + bridge:
  focus only -0.82 after 3 s of question). The bridge now
  owns the focus value, moves it by real elapsed time
  (tau 320 ms, about 1 s to cross at any frame rate),
  enforces it on every AdiStudio eval and every rendered
  frame, and overwrites the page focus so the page loop
  cannot fight it back. Verified in the real browser:
  question focus -1.00 (student), answer +1.00 (teacher),
  idle 0.00 (opening), each inside a 2 s phase. The klasik
  single-teacher page keeps its own framing untouched.

## 1.0.50
- Pak Guru camera can no longer stick on the student. The
  camera phase is now enforced on every rendered frame from
  the card state machine itself -- question card up frames
  the student, answer card up frames the teacher until the
  answer finishes, no card returns to the opening framing --
  instead of trusting the page's own focus timers, which
  could hang after the card left. If AdiStudio stage updates
  stop arriving for 1.5 s the stage fails safe to idle
  (opening framing, mouths closed) instead of freezing on
  whoever was framed last. A question whose answer never
  arrives clears after 45 s, any card clears after 240 s,
  late speech events cannot resurrect a cleared card, and
  clean stop now clears the card phase properly. Both
  supplied Pak Guru pages stay byte-identical.

## 1.0.49
- Another way to go LIVE when the platform grants no stream
  key, with the current automatic method kept as Method 1:
  category names are normalized (Edukasi -> Education), the
  push URL is read from every known room/create response
  nesting plus room/info for the created room, and one clean
  retry without category/topic runs when no room was created.
  New Method 2 in Manage Broadcast needs no stream key at all:
  start the AdiStudio virtual camera, add it as a camera source
  in official TikTok LIVE Studio with Desktop Audio, go LIVE
  there, then connect comments in AdiStudio so Pak Guru reads
  and answers from the own room; ending Method 2 stops Pak
  Guru cleanly. Manual RTMP remains as Method 3. Platform
  eligibility is never bypassed.
- Pak Guru mouth and camera follow the real speech state:
  the student is framed and mouths the question while the
  question card is up, the teacher is framed and mouths the
  answer until it finishes, then the opening framing returns
  by itself. Mouths are posed from the actual voice level on
  every rendered frame (both closed when the voice stops),
  replacing the guessed question-duration timer. Both supplied
  Pak Guru pages stay byte-identical.

## 1.0.48
- Pak Guru stage auto-recovery: the stage browser (Edge) could
  exit with code 0 during startup -- handing the launch to an
  already-running Edge or relaunching itself -- so no DevTools
  port ever appeared and the stage stayed on "Menunggu Pak Guru
  AI... / Browser Source disconnected" forever, retrying the
  identical launch. Recovery now changes strategy instead of
  repeating itself: anti-handoff launch flags from the first try
  (skip compat-layer relaunch, no background mode/startup boost),
  a truly unique throwaway profile per attempt (a leftover
  browser holding the old profile caused the same exit-0
  handoff), rotation to the next installed browser (Edge ->
  Chrome) after a startup death, software-GL then no-sandbox
  flag escalation, fast first retries (300 ms, capped 4 s instead
  of 10 s), escalation reset after a session that produced
  frames, and the browser's own stderr tail included in the
  stage error so a startup death is diagnosable on screen.

## 1.0.47
- Pak Guru visual option: Adi's newer Pak Guru scene
  (pak-guru-ai__8.html, teacher with a student beside him who
  mouths the question, answer-styled card, viewer photo in the
  reaction toast) is added as a selectable visual under
  Persona & settings -> Pak Guru visual. The previous classic
  scene is kept and stays the default, so existing installs
  look the same until the new visual is chosen. Both pages
  ship byte-identical exactly as supplied; switching visual
  restarts the stage with the chosen page, and the question /
  answer card, reactions, and clean-stop behaviour work the
  same on either visual.

## 1.0.46
- No bottom subtitle strip: it duplicated the top
  question/answer card, so the card is now the only text shown.
- Free topics: Pak Guru answers general-knowledge questions on
  any topic, not only school material; viewers joining are
  greeted by username and never asked about homework or
  assignments.
- Own-room comments only: when our LIVE has not appeared yet,
  TikTok redirects the own LIVE page to a recommended LIVE of
  someone else, and the comment reader was reading that room --
  Pak Guru kept talking about another room's comments. The DOM
  reader now only accepts events from exactly
  tiktok.com/@own-username/live, navigates back when redirected,
  and sends each visible comment once instead of every poll.
- Live Feed room resolution refuses a room that is not LIVE yet
  (status must be LIVE) or that belongs to another account, and
  never falls back to a remembered stale room when the platform
  says we are not LIVE; it waits and re-resolves our own room
  while TikTok takes time to show the LIVE. Disconnect forgets
  the room.
- External comments are accepted only while we are streaming.
- Clean stop: Stop Streaming (and turning Adi AI off) now stops
  the comment reader, clears the comment queue, pending reply
  and Gemini request, cancels queued/current speech, clears
  buffered voice audio and the speaker monitor, and clears the
  Pak Guru card -- silence immediately, no draining backlog.

## 1.0.45
- Pak Guru card bound to the real voice: the full question now
  stays on the card while it is actually being read aloud and
  while the answer is prepared, and flips to the full answer
  only after the question audio has really finished. The full
  answer stays while it is spoken, plus a brief hold, before
  the card leaves and the next comment starts. Question and
  answer are separate tracked utterances; the flip/hold are
  driven by measured playback start/finish events, never by a
  guessed-duration timer, and a stale event from an older
  question can never hide a newer card. If voice synthesis
  fails after retries, the card stays readable instead of
  vanishing mid-read. Long answers are no longer silently cut
  at 420 characters.
- Subtitle strip for Pak Guru: the sentence being spoken is
  shown low-centre (clear of the teacher and the TikTok action
  rail), advancing per sentence across the measured duration
  of the real audio — question text while the question is
  read, answer text while the answer is spoken. Honest limit:
  sync is per sentence over the measured total, not per word.
- The pak-guru-ai.html visual is unchanged, byte-identical;
  card/subtitle live in the bridge layer around it.

## 1.0.44
- LIVE actually appears, fast: a rejected RTMP publish (dead or
  expired room/stream key) is no longer swallowed — the server
  verdict is read, rejection fails with a clear reason, and the
  engine never auto-reconnects a dead key while faking a running
  LIVE. Stop clears the finished room's key, and Start with a
  signed-in account and a title creates a fresh LIVE room
  automatically when the key is missing, stale, or past its
  expire time, so one click publishes to a live room. First
  frame after publish is an IDR with metadata + AVC/AAC headers,
  and RTMP timestamps rebase to zero at publish instead of
  starting at the output clock's age.
- Pak Guru downward pulse ("detak turun") fixed: the performance
  bridge called her ukuran() every 2 s, which resets the camera
  to page-load framing for one rendered frame (measured in the
  viewer video as a jump every 2.04 s). The bridge no longer
  touches her camera; her visual is unchanged.
- Pak Guru card: a question shows the full question first while
  it is read and thought about, then flips to the full answer —
  no ellipsis truncation; the card font auto-fits long text.
  A question that was read aloud is always answered: if every
  Gemini key fails (or the answer hits a banned word), a labelled
  local fallback answers instead of leaving it hanging.

## 1.0.43
- New Pak Guru AI visual (her pak-guru-ai__6.html, embedded
  byte-identical, not redrawn) with Ryzen 3 performance tuning
  that does not change the look: WebGL renders capped at the
  24 fps stage capture rate instead of display vsync, pixel
  ratio capped/adaptive, shadow map 1024 refreshed at 10 fps,
  static scenery matrices frozen. The question card shows only
  material questions; other comment kinds leave her default
  card untouched.
- Pak Guru AI reads the comment kind first (1.0.43): every
  comment is classified as a material question, general
  question, greeting, joke, statement, or spam, and the reply
  shape follows the kind. Material questions are taught with
  room to explain and are the only comments that write on the
  chalkboard; greetings get a short username reply, jokes are
  answered in kind, statements are acknowledged without
  pretending they were questions, and spam (links, promo bait,
  repeat floods) is ignored before preread/Gemini so it never
  burns quota or a speech slot. Queue priority and Gemini
  budget follow the kind too, and non-question chatter is no
  longer read aloud before the reply.
- Fast response without false batching: normal joiners are
  greeted one by one by username; only a real burst (3+ joins
  within 5 seconds) merges into one batch greeting, and
  material/general questions jump queued join greetings.
- Accurate Jakarta date/time in the prompt (weekday, date,
  month, year, clock from the system, never guessed — no
  "malming" on a Monday), and Pak Guru keeps light jokes
  without bending facts, numbers, or the core answer.
- Jakarta-time greetings: join/opening/greeting replies use
  selamat pagi/siang/sore/malam from the real Asia/Jakarta
  clock (never selamat pagi at night), learned greetings with
  the wrong daypart are never served, and a viewer who just
  joined is greeted by username only — joining is not a
  homework (PR) assignment and is never treated as one.

## 1.0.42
- Hardware encoder actually used, faster: Self-Test on the target
  laptop (Acer Aspire 3, Ryzen 3/Vega) proved AMDh264Encoder (AMF)
  present and encoding 720x1280, but only at 24 fps. The async MFT
  submission loop waited for output on every frame, serialising
  submission on encoder latency; frames are now pipelined
  (submit, collect what is ready, return), B-pictures are off,
  quality-vs-speed is at the speed end, and MF low-latency mode is
  requested. A full input queue sheds the oldest video frame
  (counted in dropped frames) instead of erroring into the
  OpenH264 software fallback mid-LIVE. The Self-Test encode probe
  also no longer charges synthetic frame generation to the
  encoder, runs 60 frames, and uses the real 2500 kbps LIVE rate.
- Legacy bitrate forced down: old profiles still stored
  4500 kbps (diagnostics target 4628 kbps at 720x1280@30) while
  encode silently capped it. The stored value is now forced to
  the safe 2500 kbps at 720p30 on load, the safe cap itself is
  2500, and the Settings bitrate control is capped at the
  preset's safe rate, so Settings/status/diagnostics show what
  is really sent.
- Display capture probe fixed: the capture thread could hang
  inside Windows Graphics Capture start before writing any state
  (probe: method=? frames=0 last=-) and the BitBlt fallback never
  ran. Method/status are published before WGC is touched, WGC
  start runs under a 2.5 s watchdog, and a stuck start falls back
  to BitBlt (a reaper stops the late WGC control if it returns).

## 1.0.41
- Anti-lag: RNNoise denoise no longer runs when the mic is muted or
  absent (the target laptop has no microphone) and its O(n^2) queue
  is now a cursor; compose fills are row-slice/memcpy
  (pixel-identical), NV12 conversion for the hardware encoder is
  parallel-banded (byte-identical), and browser stage frames no
  longer clone the whole base64 CDP payload per frame.
- Stability: Gemini replies have a 12-second total deadline, at
  most 2 keys x 2 models per utterance, network circuit breaker,
  empty/safety answers are not retried, stale replies from a
  previous session are dropped, and the panel only claims a model
  after a proven answer. RTMP reconnect results from an old
  session are discarded (generation guard), Stop Record no longer
  kills a reconnecting stream, Live Feed reconnects after clean
  closes and resets its failure count after a stable connection,
  initial history events are no longer reacted to as fresh, gift
  dedupe cannot mutate another viewer's event, and unknown-value
  gifts no longer inflate the gift goal. Poisoned locks recover
  instead of cascading panics.
- UI clarity: Go LIVE closes Manage Broadcast/Settings, a
  persistent "Room ready" status shows after room creation, the
  main TikTok login button is first in Sign In, Manage update
  buttons only enable while LIVE with empty-title validation,
  Add Source explains why Add is disabled (empty image/scene path
  can no longer be added), and the pre-LIVE checklist is bilingual
  with a real "checking internet" state and "Go LIVE anyway".
- 199 tests passed. Server-built; laptop/LIVE proof still pending.

## 1.0.40
- Hardware encoder (AMD Vega / AMF, Quick Sync, NVENC) honesty +
  performance: Settings no longer enumerates Media Foundation
  encoders on every repaint (probe is cached; Refresh button and
  Self-Test re-check explicitly, a real output start refreshes it
  too). Status bar, Settings > Output and the Live Feed panel now
  show the encoder actually encoding with its exact MFT name
  (e.g. "AMDh264Encoder (AMD (AMF), Media Foundation hardware)"),
  amber with the exact failure reason when Auto fell back to
  OpenH264 software. Settings label now states what each mode will
  really do: Hardware-only with no hardware encoder says it will
  refuse to start instead of implying software was selected.
  Self-Test really opens the hardware encoder and encodes 30
  synthetic NV12 frames (720x1280 portrait first, then 1280x720 /
  640x480), reporting exact name, frames out and encode fps, or
  the exact failure; failed sizes stay in the report. AMD MFT
  names (AMDh264Encoder, AMD H.264 Encoder MFT, Radeon/Vega) are
  detected as AMD (AMF).
- Speech queue anti-pileup: the queue kept the oldest events at
  its caps and dropped the freshest question/gift, and nothing
  expired, so greetings could be spoken minutes stale. Now
  comments are a sliding window of the freshest few (questions
  ahead of chatter), a viewer's newer comment supersedes their
  queued older one, repeat gifts from one viewer merge into one
  thanks, join/social greetings name the latest arrivals, big
  gifts (>=100 coins) jump small queued gifts, and every kind
  expires instead of being spoken stale (chatter 35 s, questions
  90 s, social/join 45 s, gifts 240 s; manual test events and
  the opening greeting never expire). Flood simulation in tests.

## 1.0.39
- Performance round 3 + improv (Acer Aspire 3 Ryzen 3 target):
  adaptive CPU governor measures whole-tick load live and sheds
  video frames in steps when saturated (level 1: 2 of 3 frames,
  level 2: every other), audio/keyframes never shed, hysteresis
  recovery, status bar shows "Hemat CPU aktif" with what to do.
  YUV conversion split across cores (2.93 -> 1.52 ms/frame
  server-measured 720x1280); encode static 7.79 -> 6.39,
  moving 6.18 -> 4.74 ms/frame; compose upscale 1.62 -> 1.25.
  Clone elimination: idle-cache frame shared via Arc (was 3.7 MB
  clone), replay buffer only when enabled (default off previously
  cloned every encoded frame + held 30 s in RAM), NV12 into a
  reused buffer for the hardware-encoder path, engine config
  shared via Arc (was full profile clone per UI repaint + per
  engine tick; sync throttled 4x/s, scene/pause instant), JPEG
  decode without extra copy, AAC encode without per-frame collect.
  Visuals, stage files, speech behaviour unchanged.

## 1.0.38
- Performance round 2 (still lagging on her laptop, measured not
  guessed): stage browser renders 540x960 (was 720x1280, pixels
  -44%) at 24 fps speaking / ~8 fps idle, JPEG quality 70;
  compose upscales to the unchanged 720x1280 output. Integer
  single-pass YUV conversion into reused buffers (encode+YUV
  ~11.5 -> ~8-10 ms/frame server-measured at 720x1280). Idle
  compose cache: unchanged stage/HUD reuses the composed frame
  and identical idle frames encode at half rate (audio and
  speaking mouth frames never skipped). Preview while LIVE
  ~10 fps, long side 360. Visuals unchanged.

## 1.0.37
- Performance for low-spec laptops: preview pane repaints ~15 fps
  while LIVE (output keeps full fps), preview long side 480,
  headless stage browser 12 fps idle / full 30 fps while speaking
  (mouth frames prioritised), mouth-level eval 33 ms speaking /
  100 ms idle, stage JPEG quality 80. Stage visuals unchanged.
- RTMP auto-reconnect: a dropped connection no longer ends the
  LIVE or needs a manual Start click. Session/room kept, status
  "Koneksi putus, menyambung ulang...", backoff 1-30 s, headers +
  keyframe resent, timestamps continue. Manual Stop still instant.
- Mouth: stronger envelope for quiet speech + bridge max-hold so
  the mouth visibly chatters in sync on both stages, never held
  open, closes when voice stops.
- Pak Guru AI: answers straight to the point, simple language per
  SD/SMP/SMA level, one everyday example, short steps, no rambling.
  Chalkboard text no longer changes: it stays her file's own
  "Silakan Bertanya / Apa Saja! / Tulis di kolom komentar ya".
- Per-viewer discussion context: follow-up comments from the same
  viewer continue their own thread (bounded, no cross-viewer leak).

## 1.0.36
- Pak Guru AI persona now uses Ximena's own complete classroom
  scene (`pak-guru-ai.html`, embedded byte-identical): teacher at
  a desk, chalkboard, monitor, clock — shown whole exactly as her
  file renders it, with NO Micin accessories (gift menu/HUD
  rings/collar/title/waveform/narration strip) drawn over it.
- Switching persona switches the stage automatically: Guru =
  her Pak Guru AI scene, other personas = her Adi AI head page.
  No fallback head/scene either way.
- Her chalkboard shows the viewer's question while it is read
  aloud, then the short answer (max 3 lines); idle restores her
  own default board text. Her control panel is hidden from the
  stream; mouth chatters from the real TTS level through her own
  analyser path; join/comment/gift fire her scene's own reaction
  poses (REAKSI) once per utterance with the viewer's name.

## 1.0.35
- Greetings vary naturally, no more template repeats: large banks
  (24 join / 12 returning / 12 follow / 10 share / 10 like /
  16 gift), last spoken phrases remembered so the same greeting
  never repeats back-to-back. Gemini prompt forbids repeating
  recent greetings and gets new/returning/multi-join context.
  Local bank collects Gemini greeting skeletons (persisted);
  key-failure fallback serves a fresh learned greeting instead of
  repeating the last answer verbatim.
- Idle talk OFF: silent + LISTENING when nobody interacts; only
  join/comment/gift/follow/share/like and the opening greeting.
- New Guru teacher persona preset (SD/SMP/SMA, all subjects,
  playful science) added in Persona & settings; existing personas
  kept, preset text fills only when unedited, small offline
  science bank for template mode. Guru name is automatically
  PAK GURU AI on stage and in self-introduction; older personas
  stay ADI AI.

## 1.0.34
- LIVE audio chop fixed: TTS ring was capped at 2 s like live
  capture, cutting the start of longer utterances. Queued speech
  now has a 90 s buffer fed in paced 200 ms chunks. Voice path is
  100% digital (TTS -> mixer -> AAC -> RTMP), no mic needed;
  speaker monitor runs in parallel and cannot block the mix.
- RTMP sending is async (dedicated thread + queue): network stalls
  no longer block encode/audio. Non-key video frames drop (counted)
  under uplink pressure; audio never drops.
- Safe bitrate: 720p30 default 2500 kbps, hard cap 2800 even for
  old profiles storing 4500; recommendations lowered per preset.
- Video timestamps from the audio sample clock (A/V sync under CPU
  stalls); H.264 low complexity + frame-skip at every preset.
- Status bar shows real send bitrate, RTMP queue KB, dropped video
  frames and TTS underruns while streaming.

## 1.0.32
- Stage proportions re-measured side-by-side against the reference
  example: head left-of-centre with its own column, gift menu right
  without overlapping the head (text whole, right-aligned), gift
  goal below the TikTok header safe area, broken HUD arcs, wide
  collar, thick tapered waveform, narration strip above the TikTok
  comment area. Layout is fractional, so it fits any portrait
  LIVE size.
- Fixed accessories missing in the real app: hud.enabled was only
  set when Adi AI spoke, so a failed greeting left a bare head.
  Stage is now complete whenever AI Co-host is ON, offline too.
- Narration strip only while a comment is read / answer spoken;
  no idle text sitting on stage.
- Comment reader browser is truly headless (no window, no Edge
  taskbar icon); only the login window you press appears. Head
  browser was already headless.
- Mouth syncs to the real TTS audio envelope per 33 ms frame:
  voice starts -> mouth moves, pauses/stops -> mouth closes.
  No timer guessing.
- Fast comment response: newest comment jumps the queue (stale
  comments dropped), comments/gifts skip the idle cooldown, the
  comment is read aloud while Gemini thinks, fastest Gemini model
  first with shorter timeouts/backoff.
- Stop Streaming stops now: RTMP disconnects and UI goes Offline
  immediately; the platform LIVE room is finished in parallel with
  the owner's session instead of waiting for the push timeout.
- Event dedupe: chat/gift/like/share/follow/join arriving via
  both websocket and DOM reader (or initial batch + live) are
  shown and answered once (kind+user+content within 15-20 s).

## 1.0.31
- Removed the recent-chat list from the Adi AI stage entirely,
  matching the reference: a viewer's comment only appears in the
  bottom narration strip while Adi AI reads it aloud, then the
  strip shows Adi AI's answer. No stacked comment list on stage.
  Gift goal, her head + HUD rings + collar, gift menu, title,
  SPEAKING waveform and narration strip unchanged.
- Status label follows the bot like the example: SPEAKING in
  orange while talking, LISTENING in calm cyan while waiting for
  comments; rules and waveform change colour/speed with it.
  Gift menu text matches the example exactly (NEON PINK & PULSE,
  CYBER BLUE + KACAMATA & HEADSET, SOLAR FLARE + JOGET, VOID
  PLASMA + PETIR, MAHKOTA 3D + SEMUA!, Gift goal).

## 1.0.30
- Adi AI persona: clear consistent fun Indonesian LIVE-host persona
  in every Gemini prompt, editable in Persona & settings (stored,
  reset button).
- Short replies by budget per event (comment 2 sentences/220 chars,
  gift 2/180, social/new viewer 1/140, opening 3/280), enforced via
  prompt + maxOutputTokens + sentence-boundary trim.
- Bounded Gemini context: last 8 turns only, truncated lines.
- Isolated TikTok LIVE window opens hidden/minimized in the
  background, never steals focus; only explicit login is visible.
- Stage accessories matched to the reference: HUD rings + ticks,
  collar plate with dots, bright gift-goal bar, floating gift menu,
  bigger title, letterspaced SPEAKING, wide orange waveform,
  full-width narration strip. Head remains her own file only.

## 1.0.28
- Native fallback head REMOVED entirely: the Adi AI stage is only
  Ximena's own ai-host-manusia.html. While its browser frame has not
  arrived, the stage shows background + "Menunggu kepala Adi AI…"
  with the exact reason (stage + panel), never a substitute head.
- Head browser runs whenever AI Co-host is ON, including offline
  preview before LIVE; AiCohost is a dynamic preview source again
  (30 fps pacing + no stale cached fallback frame).
- Balanced stage composition offline too: gift goal + gift menu
  visible, title/waveform below the chin, idle narration/status
  box at the bottom, no half-empty black frame.
- Gemini connection hardened: model list gemini-3.8-flash ->
  gemini-flash-latest -> gemini-2.5-flash with automatic fallback
  on 404 (no retired 2.0-flash anywhere), connection retry with
  backoff, pooled keep-alive connection, system proxy honoured
  (env + Windows Internet Settings), all DNS addresses tried,
  human DNS/timeout/TLS/proxy errors, panel shows active model +
  live retry status.

## 1.0.26
- Adi AI stage tidied to the reference layout: gift-menu panel with
  proper icons, ADI AI title + SPEAKING waveform, chat pills,
  content-sized narration box, centred gift goal, clean
  glasses/headset lines.
- Copy/paste fixed (eframe clipboard feature was missing) +
  right-click Paste on the API key field.
- Unlimited Gemini API keys with round-robin rotation and
  automatic move to the next key on limit/429; DPAPI-local, masked.
- One locked voice (Ardi/Gadis): small prosody moves, retry with
  backoff+jitter on a reused connection, circuit breaker, phrase
  cache + prewarm, sentence splitting, prefetch pipeline.
  Local/robot fallback voice removed entirely.

## 1.0.24
- Adi AI stage is Ximena's own `ai-host-manusia.html` rendered via
  the isolated browser; controls hidden, mouth/colour/gift driven
  by AdiStudio, question card + karaoke caption overlays, no watermark.
- Chat/gift connect matched to AdiLive/teddytravolta
  (tiktok-live-connector) technique: fresh room resolve, Euler
  signing, full ws params, echo-protocol, enter-room/hb/ack frames.
- Human mic errors, pre-LIVE checklist, RNNoise suppression,
  snap guides, remux MKV->MP4, first-run wizard.
- Security: UUIDv4 web-remote token, remote XSS fix, panic=unwind
  with supervised provider/chat threads, clean-clone test fixtures.
