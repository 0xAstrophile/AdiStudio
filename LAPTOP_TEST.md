# AdiStudio — Tes di Laptop Ximena (sekali jalan)

Tujuan: membuktikan item yang hanya bisa dibuktikan di laptop/akun
Ximena. Hasilnya kirim balik file laporannya saja — laporan tidak
berisi session cookie, stream key, atau token.

## Persiapan
1. Install AdiStudio-Setup.exe versi terbaru dari GitHub Release
   0xAstrophile/AdiStudio. SmartScreen mungkin memperingatkan
   (installer belum ditandatangani): More info > Run anyway.
2. Buka AdiStudio. Catat RAM/CPU di Task Manager saat idle.

## Self-Test bawaan
3. Tools > Self-Test / Diagnostics > Run Self-Test.
4. Baca hasil Hardware: display, window/game, kamera, mic, desktop
   loopback, per-app audio, hardware encoder (NVENC/QSV/AMF),
   virtual camera, benchmark 1080p60, RAM/CPU, folder rekaman,
   browser engine, scrcpy, TTS. FAIL/WARN catat apa adanya.
5. Verifikasi manual hardware:
   - Tambah Display Capture, Window Capture, Game Capture, Camera:
     gambar muncul, tidak hitam, tidak kepotong.
   - Mic + Desktop Audio: VU bergerak, rekam 30 detik, putar hasil:
     suara dua-duanya masuk, tidak dobel/echo.
   - Settings > Audio per-app: pilih satu aplikasi, pastikan hanya
     aplikasi itu yang terdengar di rekaman.
   - Tools > Start Virtual Camera (Windows 11): buka Windows
     Camera/Chrome/Zoom, pilih AdiStudio Camera, gambar muncul.
   - Settings > Video 1080p60 + Encoder Auto: rekam 1 menit, cek
     file 1920x1080 dan Task Manager CPU/GPU. Kalau berat, balik
     720p30 (default laptop kentang).
   - Mobile Cast: Android USB/Wi-Fi (scrcpy) dan/atau AirPlay dari
     HP di Wi-Fi yang sama; gambar + suara HP masuk.
   - Browser Source: URL widget alert asli; gambar realtime dan
     suara widget masuk mixer.
6. Verifikasi akun/LIVE (akun sendiri saja):
   - Sign In: scan QR pakai HP sendiri (atau browser session).
   - Manage Broadcast: judul/kategori/topik, buat LIVE room.
     Kalau ditolak platform, screenshot/copy pesan errornya persis.
   - Start Streaming: chat/gift/follow/like/viewer masuk Live
     Feed, kirim chat dari AdiStudio, Alert Box bunyi saat gift,
     Viewer Wishes menghitung gift, Boost status sesuai akun.
   - Pause LIVE: layar jeda tampil, koneksi tidak putus.
   - 1.0.4 LIVE Goal (Extras): buat goal gift+target, pin, refresh,
     cancel; catat persis pesan platform bila ditolak.
   - 1.0.4 judul mid-live: Manage Broadcast > Update Title
     (mid-live) saat LIVE; cek judul berubah di HP penonton.
   - 1.0.4 panel LIVE Studio: buka TikTok LIVE Studio resmi +
     login, lalu Extras > panel Promote/Viewer Wishes/Co-host/
     Multi-Guest/LIVE Goal; panel harus terbuka di Studio resmi
     (code -1 = eligibility/LIVE state menolak, catat).
   - 1.0.4 ReaStream asli: DAW (REAPER/FL) ReaStream Send
     identifier "default" ke IP laptop ini, AdiStudio Settings >
     Audio > ReaStream aktif, izinkan firewall UDP 58710; suara
     DAW masuk mixer tanpa putus-putus berarti.
   - Dual LIVE landscape+portrait bila eligible.
   - Sesi panjang 30+ menit: stabil, RAM/CPU dicatat.
7. Di Self-Test, centang item MANUAL yang benar-benar lulus.
   Yang gagal jangan dicentang.
8. Export Report (.txt) — file `AdiStudio-SelfTest.txt` di folder
   rekaman. Kirim file itu + screenshot Task Manager + pesan error
   apa pun ke Muse. Jangan kirim session cookie/stream key.

## Kriteria 100%
Bar 100% hanya tercapai bila checklist hardware + akun di atas
lulus di laptop/akun Ximena dan beda yang tersisa di AUDIT.md
(Boost beli in-app, gift bar resmi Viewer Wishes, signing,
multi-guest platform, metadata mid-live, ReaStream asli) sudah
tertutup atau diterima eksplisit sebagai beda permanen.
