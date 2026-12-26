AdiStudio 1.0.9 — native Rust live studio for Windows (no Electron/WebView)

Exactness phase 3:
- iPhone USB capture wired end-to-end (CoreDevice displayservice via
  idevice, MIT pure Rust): usbmux discovery, Trust pairing guidance,
  iOS 17.4+ + Developer Mode checks with exact fix steps, RTP/HEVC
  depacketize, Media Foundation HEVC decode into the source pipeline,
  Connect/Disconnect + live status in the iPhone USB popup. Honest
  errors at every step; iPhone audio packets are counted, not decoded
  yet (codec unconfirmed on device). Needs proof on a real
  iPhone+laptop — not claimed hardware-proven.
- Compact, neat UI: tighter spacing/padding everywhere, aligned docks,
  consistent control heights, Scenes template buttons no longer
  truncated.
- Subtle modern animation: hover/press transitions, host notices
  slide+fade, smooth meters. Restrained, no heavy repaint, low-spec
  friendly.
- Settings labels fully bilingual ID/EN (hotkey names included).
- Real-account test fixes: live room resolve (data.user.roomId),
  QR rate-limit (error_code 7) no longer kills QR login — it waits
  with the platform message and backoff; honest warning when the
  network gets no QR token (use Login Otomatis dari Browser, the
  main path); Live Feed error now shows HTTP status + body size;
  stopping stream honestly notes LIVE ends shortly after, not
  instantly (no verified finish endpoint).

Honest limits: unofficial client, own account only,
account-restriction risk; QR confirm and iPhone USB still need proof
on your laptop/iPhone; 100% exact-match not claimed yet.
