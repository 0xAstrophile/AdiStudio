AdiStudio 1.0.17 — full UI audit: no dummy controls, clearer flow, calmer visuals, lighter preview

Every menu, dock, dialog and Settings tab was audited. Anything
that did nothing was fixed, removed, or now honestly explains its
platform limit.

Fixed dead/dummy controls:
- iPhone USB source now actually starts (it was added but its
  provider never spawned, so it stayed black forever).
- Chatbox message limit now applies (was hardcoded).
- "Check automatically" for updates now really checks once at
  startup, in the background.
- Memory Guard now really lowers preview detail/repaint under RAM
  pressure (output unaffected).
- Web Remote shows a real QR code for your phone (was promised in
  the label but never drawn).
- Removed the Custom CSS field that was stored but applied nowhere.
- Manual cookie login errors are now visible where you typed.
- About shows the real version (was stuck at 1.0.11); Shortcuts
  list corrected (no more Ctrl+P that did nothing).
- Reset Filters resets everything; border color picker added.
- Multitrack labelled MKV-only with a warning for MP4/FLV;
  Encoder Auto vs Hardware-only now differ honestly.
- Docks menu really shows/hides dock panels; Pause Screen is
  disabled while not LIVE; templates keep an undo point (Ctrl+Z);
  duplicate/delete with no selection explains itself.
- Auto-Scene rules and plugins can be deleted; PluginOverlay can
  be added with its path from Add Source.

Clearer flow (Indonesian labels):
- Masuk -> add source (+) -> Suara Komputer/Mikrofon -> Atur
  Siaran -> Mulai LIVE. Welcome shows the 3-step first LIVE;
  Tutorial rewritten in both languages with the same labels.
- Controls shows one line: "LIVE sebagai @you" (clickable).
- Live Feed counters read Penonton/Suka/Hadiah (was V/L/G),
  duplicated stats removed, chat area flexes, "Pop out" renamed
  Jendela Statistik because it shows stats (chat stays in dock).
- Manage Broadcast: title counter (max 32 enforced), category
  quick-picks, button becomes "Akhiri LIVE" while streaming.
- Boost budget explained in US cents with live dollar conversion.
- Source types have Indonesian names in Add Source.

Visuals:
- One type scale, consistent radius/spacing, calm selection tint
  instead of full blue blocks, contrast fixes (Senyap, Jeda).
- Responsive for small laptops: quick bar hides when narrow,
  Live Feed narrows, docks resize + scroll instead of clipping,
  Settings/Properties/Filters scroll, toolbar wraps.
- Saved UI scale/font now apply at startup.

Performance:
- Capture throttled to ~30 fps before copying frames (was display
  refresh rate); one less full-frame allocation per frame; camera
  capped at 30 fps; static-scene preview no longer recomposes and
  re-uploads every repaint; profile autosave only writes on change.

Honest limits (unchanged):
- Unofficial client: account restriction risk is real; your own
  account only, session stays local (DPAPI on Windows).
- Chat/gift reading depends on the platform's signing-protected
  endpoint and may be refused; AdiStudio says so, never fakes it.
- Boost payment/eligibility, official Viewer Wishes bar and
  platform multi-guest invite stay in the official app.
- Real LIVE/account/hardware behaviour must still be verified on
  your laptop — Tools > Self-Test. 100% exact-match not claimed.

Assets: AdiStudio-Setup.exe, AdiStudio-Portable.zip,
SHA256SUMS.txt, PROVENANCE.md. Verify downloads against
SHA256SUMS.txt.
