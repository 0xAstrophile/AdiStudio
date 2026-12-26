# Changelog

Release notes per version live in the GitHub Releases:
https://github.com/0xAstrophile/AdiStudio/releases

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
