# Changelog

Release notes per version live in the GitHub Releases:
https://github.com/0xAstrophile/AdiStudio/releases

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
