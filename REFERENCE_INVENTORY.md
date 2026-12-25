# AdiStudio — Reference Inventory (inventaris referensi awal)

Tanggal: 25 Desember 2026. Metode Ximena: pelajari referensi awal teliti jangan sampai ada yang kelewat; GitHub open source lain hanya penunjang lawful untuk menyamai referensi awal.

## Sumber utama (verifikasi langsung 2026-12-25)

- [W] wans-studio/tiktok-studio-rust---by-jiwandev — README/galeri v1.6.8, SECURITY dirujuk, releases v1.6.3–v1.6.8, issues. Repo hanya README.md+SECURITY.md+images/, tanpa source/LICENSE/NOTICE di root saat dicek; README mengklaim GPL-3.0-only. https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev ; releases https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/releases ; v1.6.8 https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/releases/tag/v1.6.8 ; issue GPL https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/4 ; issue mute hotkey https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/2 ; issue live room rejected 10011 https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/9 ; issue canvas portrait https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/13
- [U] hayzeedsukacuking/tiktok-studio-lite — README lengkap (v1.6.4 stable, main dev, v1.6.5 full beta terpisah), GPL-3.0-only+NOTICE, source lengkap. https://github.com/hayzeedsukacuking/tiktok-studio-lite
- Lokal read-only: SPEC.md, REFERENCES.md, VISUAL_AUDIT.md, AUDIT.md di folder ini (status AdiStudio diambil dari AUDIT.md fase unofficial-lawful; **PV = perlu verifikasi parent** karena child paralel sedang mengedit kode).
- Screenshot: galeri [W] v1.6.8 (Welcome, 9 tab Pengaturan+font, tab Pembaruan, slider+Atur siaran, VU+Soundboard, Pause LIVE, Live Feed Pop-out+Goody Bag, Drag+Studio Preview, Kamera & Perangkat 5 popup, Add Gifts+Tutorial, popup seragam, verifikasi, layar jeda 720x1280/1280x720) dan galeri [U] (workspace, Studio Mode, Edit menu, transform/crop, filters, import/export, 15 source types, mixer, Live Feed/alert, Extension Hub, mobile cast 4 cara, Viewer Wishes, Manage Broadcast/Boost, Video/Output/Adaptive/Diagnostics, Virtual Camera/LIVE Summary, hotkeys/highlight, preview modes, switch account/audio filters/CPU/logs, preset Comic Pop/Royal Gold/Signal HUD, beta Double/YouTube/Multi-Guest/Goody Bag/USB casting). Catatan [U]: screenshot beta offline demo data contoh, sebagian menu beta tidak ada di v1.6.4 — screenshot bukan bukti stabil.

Status: **ADA**=AUDIT bilang sudah+ada bukti server, **BEDA**=ada tapi beda/belum persis, **BELUM**=tidak tercatat di AUDIT, **LAPTOP**=hanya bisa dibuktikan di laptop/akun Ximena. ⭐=item yang sebelumnya kelewat/belum tercatat eksplisit di AUDIT.md.

## 1. Inventaris per kategori

### Menu bar & jendela utama
| # | Referensi persis | Sumber | AdiStudio |
|---|---|---|---|
|1|Menu `File Edit View Docks Scenes Sources Tools Help`, kanan nama scene/profile+status|VISUAL_AUDIT dari screenshot [W]/[U]|ADA|
|2|⭐Menu LIVE Widgets aksi langsung + tombol Extension Hub sendiri; navigasi konsisten ID/EN|[W] v1.6.6 releases|BELUM/PV|
|3|⭐Welcome popup pilih Bahasa Indonesia/English + skala UI 100/110/125/150%, Ctrl+0 reset 100%|[W] v1.6.6|BELUM/PV|
|4|⭐Ganti Font Antarmuka sistem Windows di tab Umum + tombol Bawaan (26px)|[W] README v1.6.8|BELUM/PV|
|5|Notifikasi editor melayang kanan atas|[W] v1.6.7|BELUM/PV|
|6|Warna: near-black blue-grey #0b0e14-ish, panel sedikit terang 1px border, biru seleksi #2f6bff-ish, merah LIVE/record, amber lock, hijau online; slider track #30394A+isi biru|VISUAL_AUDIT; [W] v1.6.8|ADA (slider PV)|

### Canvas / preview
|7|Canvas kiri ~62%, Live Feed kanan; bawah canvas zoom `- 30% +`, `Scale to Window`, kanan `1920 x 1080 \| 60 FPS`|VISUAL_AUDIT|BEDA: AdiStudio 1280x720\|30FPS jujur laptop kentang|
|8|Scale to Window vs Actual Size, grid canvas toggle, dock resize/hide|[U] Scenes and canvas|BEDA/PV grid+actual|
|9|Preview Normal (target s.d. 60FPS), Low Power, Eco (preview dijeda output jalan), ⭐Compatibility Preview 8FPS (dev)|[U] Preview and performance|BEDA/PV|
|10|⭐Memory Guard turunkan detail preview saat RAM rendah; cache preview dibatasi, browser overlay nonaktif dikurangi|[U]|BELUM/PV|
|11|Snap line merah saat drag, indikator lock merah, selection outline merah+square handles+label nama/ukuran, pill dimensi aman layer kecil|[W] v1.6.8/v1.6.4; VISUAL_AUDIT|ADA sebagian, snap PV|
|12|⭐Open Preview jendela terpisah: rasio terjaga, pilihan Program & orientasi, Canvas resolution s.d. 1920px sebelum LIVE/rekam; preview monitor kedua ~30FPS fullscreen game|[W] v1.6.7/v1.6.5|BELUM/PV|
|13|⭐Edit Portrait terpisah penuh + edge-snapping, auto-fit overlay, tombol 1-klik Top/Mid/Bot/Auto Portrait|[W] v1.6.5|BELUM/PV|
|14|Transform: drag handle, X/Y/W/H, resize proporsional, Shift+drag stretch, Alt+drag crop, Fit/Fill/Stretch/Center/Flip H/Flip V/Reset, arrow-key nudge|[U]; VISUAL_AUDIT toolbar|ADA, Shift/Alt/arrow PV|

### Scenes / dock bawah (5 panel)
|15|Scenes: toggle Landscape\|Portrait (dock sempit 16:9/9:16), Double Layout, list scene aktif biru, +/trash/up/down, Import|VISUAL_AUDIT; [U]|ADA|
|16|Landscape/Portrait: scene list, posisi, resolusi terpisah; mixer bersama; switch pertama copy+fit; ⭐Settings>Video>Lock orientation outside Scenes tabs|[U]|ADA, lock PV|
|17|Sources: label orientasi kanan, row ikon tipe+eye+lock (amber), +/trash/gear/up/down, ⭐kotak Cari sumber...|VISUAL_AUDIT; [W] v1.6.8|ADA, search PV|
|18|Audio Mixer dock, Scene Transitions dock (Fade dropdown, Duration 300ms), Controls dock|VISUAL_AUDIT|ADA|
|19|⭐Templates scene kamera+gameplay 1 klik: Portrait kamera di atas gameplay, Landscape kamera di pojok|[W] v1.6.7|BELUM/PV|
|20|Import Scenes: Studio Lite/OBS JSON, Streamlabs JSON, .overlay, .ttls bundle; add vs replace; Export JSON vs Portable Bundle .ttls (media/LUT ikut)|[U] Import/export|BEDA: AUDIT hanya Import+profile JSON; format OBS/Streamlabs/.ttls PV|
|21|Backup/Restore Profile JSON menu Scenes/Settings; pemulihan profil rusak|SPEC; [W] v1.6.5|ADA sebagian|

### Studio Mode, transitions, Double Layout
|22|Studio Mode Preview kiri Program kanan tombol biru Transition tengah caption Fade 300ms; edit Preview Program tetap tayang|VISUAL_AUDIT; [U]|ADA|
|23|Transisi Cut/Fade/Slide/Swipe/Fade to Color + durasi; ⭐media source clone tanpa restart/black flicker (CloneVisual), hot-reload Text/Color PNG live|[U] v1.6.4 highlights|BEDA: AUDIT Cut/Fade saja|
|24|Double Layout: Edit 16:9/Edit 9:16 independen, Dual LIVE dua orientasi (2 encoder+bandwidth, eligibility); [W] Dual Canvas Landscape kiri Portrait kanan, Copy Layout konfirmasi/Copy Landscape→Portrait, Fokus Dual Canvas/Fokus Edit, Rotate terpisah, ringkasan Dual Canvas Split bawah slider|[U] beta; [W] v1.6.5–v1.6.7|BEDA: dual encode ADA server, UI Copy/Fokus/Rotate PV; Dual LIVE akun LAPTOP|
|25|⭐YouTube Double Stream (beta/extension): pilih orientasi ke YouTube, kontrol output terpisah|[U] beta|BELUM/PV|

### Sources (15 tipe [U] + tambahan [W])
|26|Game Capture (+audio game opsional, cek ulang setelah restart, ⭐verifikasi pengganti anti layar hitam, Roblox WGC forbidGameInject)|[U]; [W] v1.6.7|ADA (window WGC), anti-black PV|
|27|Window Capture (⭐BitBlt No Yellow Border, tombol cepat ke Display, lock tidak salah pindah)|[U]; [W] v1.6.5/v1.6.7|ADA, BitBlt PV|
|28|Display Capture + opsi cursor (notifikasi bisa tampil)|[U]|ADA|
|29|Camera/Video Capture Device: webcam/capture card/virtual cam, resolusi/FPS device; ⭐Capture Card Dedicated HDMI USB Elgato/AVerMedia + Auto-Link Audio HDMI + Fit tengah|[U]; [W] v1.6.5–v1.6.6|ADA kamera, dedicated card PV|
|30|Mobile Cast (lihat §Mobile)|[U]|BEDA|
|31|Browser Source transparan URL/dimensi/FPS, contoh Saweria/SociaBuzz/StreamElements, ⭐gain/mute per source tanpa reload, sandbox isolasi, redaksi token URL saat export|[U]; [W] v1.6.7/v1.6.3|BEDA: Edge headless re-render, audio per-source PV|
|32|Media Source video/audio lokal volume/loop/hardware decoding, ⭐clone saat transisi|[U]|BEDA: hanya H.264+AAC MP4/MOV|
|33|Image, Image Slideshow (cycle), Text, Color Source; ⭐hot-reload edit Text/Color/Image instan assetRev, auto-rebuild aset Text hilang|[U]; [W] v1.6.4/v1.6.7|ADA, hot-reload PV|
|34|Alert Box source, Viewer Wishes source, ⭐Chatbox Overlay source di Widgets (jumlah pesan/font/warna/transparansi), ⭐Counter & Timer 1-klik WINSTRIKE/Countdown/Stopwatch|[U]; [W] v1.6.7/v1.6.5|BEDA/BELUM counter|
|35|Group + nested scene (reuse webcam+border), layer reorder/hide/lock/duplicate|[U]|ADA|
|36|Add Source dialog: dark card, judul+ikon, Create new dropdown, Name, device/window dropdown+refresh, Make source visible, Cancel/Add biru|VISUAL_AUDIT|ADA|
|37|⭐Pintasan di Sources→+: Android USB/Wi-Fi langsung scrcpy, Cast iPhone USB/AirPlay (ganti baris generik Mobile Cast)|[W] v1.6.7|BELUM/PV|

### Properties / Filters
|38|Source toolbar: nama, Properties, Filters, Pos, X/Y/W/H, Fit Fill Stretch Center Flip H Flip V Reset|VISUAL_AUDIT|ADA|
|39|Visual filters: Chroma Key, Color Correction, Sharpen, Rounded Corners, Border, Apply LUT (.cube)|[U]|BEDA: AUDIT chroma+LUT+brightness/contrast/saturation/opacity; sharpen/rounded/border PV|
|40|⭐Face Beauty: Skin Smooth/Brighten/Warmth/Detail Sharpen/Background Blur, preset Natural/Studio Glow/Soft Korean/Clean Sharp/Reset, frame Normal/Rounded/Circle|[W] v1.6.4|BELUM/PV|
|41|⭐Face AR: Lighting Glow, warp Elongate/Muka Lonjong, kacamata/stiker AR, Face AR Pack di Extension Hub, filter baru disiapkan sebelum lama dilepas|[W] v1.6.5/v1.6.7|BELUM/PV|
|42|⭐Auto-Trim Frame emulator/scrcpy (potong bingkai/sidebar)|[W] v1.6.4|BELUM/PV|

### Audio
|43|Channel Desktop Audio, Mic/Aux, App Audio isolasi aplikasi; meter/fader/mute; capture game/window audio (peringatan echo dobel)|[U]|ADA, per-app LAPTOP Win11|
|44|Advanced Audio Properties: monitoring (Off/Only/And Output), balance, sync offset, Downmix to Mono|[U]; [W] v1.6.4|BEDA/PV|
|45|Audio filters: Noise Suppression, Noise Gate, Gain, Compressor, Limiter, 3-Band EQ, Auto Gain, Echo Cancellation bila didukung|[U] dev|BEDA/PV — AUDIT belum rinci|
|46|⭐Pro Audio OBS Expert: input dB presisi 0.0dB/double-click reset, Gain -30..+30dB, Gate Close/Open/Attack/Hold/Release, Compressor Simple+Expert Ratio/Threshold/Attack/Release/Output Gain+Gain Reduction meter, Limiter anti-clip, Mic Hardware Boost|[W] v1.6.4|BELUM/PV|
|47|VU segmented -60..0, dB readout, fader biru, speaker/mute, gear+overflow; ⭐VU 60FPS polling 33ms instant attack exponential decay gain maks +18dB, hapus pill Global, fader merata per dB|[W] v1.6.8/v1.6.7; VISUAL_AUDIT|ADA dasar, 60FPS PV|
|48|⭐Broadcast Loudness 720p: Auto Makeup Gain, preset TikTok Broadcast Loud, limiter -1.5dB, headroom 8x/+18dB; DSP/ducking, ⭐Audio Ducking sidechain + Per-Scene Audio Binding|[W] v1.6.5/v1.6.3|BELUM/PV|
|49|⭐Multi-Track Recording T1–T6 preset Stream+Split Mic/Desktop di Settings>Audio|[W] v1.6.3|BELUM/PV|
|50|Soundboard: pad berwarna Launchpad, 12 preset SFX bebas hak cipta + custom .wav/.mp3/.ogg/.flac, hotkey + Web Remote, strip sejajar menu ⋮ Lock Volume/Open Soundboard|[W] v1.6.4–v1.6.8|BEDA: AUDIT 4-pad WAV saja|
|51|⭐ReaStream DAW Receiver UDP 58775: FL Studio/REAPER/ASIO ke mixer tanpa OBS/VB-Cable, popup ReaStream DAW|[W] v1.6.5/v1.6.8|BELUM/PV|

### Live Feed, platform, alert, wishes
|52|Live Feed header green dot, viewer/like/gift counts, pop-out/pin/gear, event cards avatar/komentar/follow/join/like/share/gift, balasan host, filter event, zoom, chat input bawah|VISUAL_AUDIT; [U]|ADA UI+wiring unofficial, LAPTOP bukti nyata|
|53|Pop-out pin always-on-top/glass, transparansi, click-through Ctrl+Shift+L unlock + tombol merah Unlock Live Chat, ⭐header 3 baris, drag debounce 450ms, tetap tampil saat minimize, Pinned Join Bar bawah, scroll komentar terbaru di bawah, chat Unicode non-Latin|[U]; [W] v1.6.4–v1.6.8|BEDA/PV detail pop-out|
|54|Custom CSS subset nama/pesan/avatar/card/accent + ⭐preset Comic Pop/Royal Gold/Signal HUD + CSS variables preview; deteksi CSS eksternal saat import|[U]; [W] v1.6.3|BELUM/PV|
|55|Alert Box: pilih event gift/follow/subscribe, kustom card+suara, test alert, ⭐tahan banjir gift, pesan ID 0/kosong tetap masuk, status koneksi jelas|[U]; [W] v1.6.7|ADA dasar, LAPTOP gift nyata|
|56|Viewer Wishes: Tools>Viewer Wishes, install gift catalog, pilih 2–6 gift+aksi, Start round hitung gift/combo, Stop & reset, ⭐Add Gifts worker 8-thread timeout 6s|[U]; [W] v1.6.8|BEDA: lokal dari chat, bukan gift bar resmi; LAPTOP|
|57|⭐Pin comment lokal, Goody Bag (Lokal) undian acak penonton unik dari chat tanpa koin/API; Goody Bag resmi beta: rules/durasi/winners/total coin/history (eligibility)|[W] v1.6.8; [U] beta|BELUM lokal / LAPTOP resmi|
|58|⭐Klik angka viewer → hingga 20 nama penonton terdeteksi dari join/leave|[W] v1.6.7|BELUM/PV|
|59|⭐TTS lokal Windows SAPI baca gift/follow/komentar/join|[W] v1.6.3|BELUM/PV|
|60|⭐Multi-Guest beta: undangan/join request in-app, guest audio-only jadi guest card, kamera perlu verifikasi live|[U] beta|BELUM/LAPTOP|
|61|⭐LIVE Highlight Ctrl+H / Tools>Mark LIVE Highlight setelah 2 menit, eligibility TikTok, hasil di LIVE Center|[U] dev|BELUM/LAPTOP|
|62|LIVE Summary pasca-stream: aktivitas, transkrip chat search, Copy Summary/Copy Chat, Top Viewers/Top Gifters|[U]|BELUM/PV|

### Dialog: Sign In / Account / Manage Broadcast / Boost / Settings
|63|Sign In QR code / browser login resmi / session import, tanpa stream key; ⭐hardening navigasi HTTPS domain resmi saja, captcha/verifikasi ke popup privat host|[U]; [W] v1.6.7/v1.6.3|ADA wiring, LAPTOP scan akun|
|64|Account: switch s.d. 12 profil tersimpan, +Add account, share scenes/settings, expired re-login, hanya saat stop stream/record|[U] dev|BEDA/PV jumlah 12|
|65|Manage Broadcast/Atur siaran: judul, kategori/topik, tag game, cek Boost Cards/promosi sebelum LIVE, ⭐3 kartu tombol Selesai selalu terlihat, judul/tag dipertahankan saat retry tanpa cover ditolak, slider bitrate|[U]; [W] v1.6.8/v1.6.7|ADA wiring, LAPTOP room create|
|66|Boost/Refresh/Account di Controls; Boost Cards sebelum sign-in screenshot; pembelian Promote berbayar 18+/follower minimum (AUDIT)|VISUAL_AUDIT; [U]|BEDA: status+link resmi, bukan beli in-app; LAPTOP|
|67|Settings 9 tab kartu: Umum, Siaran, Keluaran, Audio, Video, Adaptif, Pintasan, Pembaruan, Tentang (EN General/Stream/Output/Audio/Video/Adaptive/Hotkeys/Updates/About); jendela resize pojok|[W] v1.6.8/v1.6.6|BEDA: AUDIT 7 tab tanpa Adaptive/Updates eksplisit|
|68|Settings>Video canvas dimensions/FPS; Output encoder+bitrate video/audio, folder/format/bitrate record; Adaptive respon koneksi; ⭐resolusi 144p–1080p lengkap|[U]; [W] v1.6.5|BEDA/PV|
|69|⭐Tab Pembaruan/Updates bawah Pintasan: Cek Pembaruan, notifikasi terbaru, Unduh & Pasang Update (Setup) / Portable ke GitHub; cek diam-diam 4 detik setelah Welcome+Check Engine, tunda saat LIVE/record, Lewati versi ini|[W] v1.6.8/v1.6.7|BELUM/PV|
|70|⭐Tutorial popup 2 kolom 780x480 langkah bernomor; Welcome, Menyiapkan engine, Remote Control QR popup seragam|[W] v1.6.8|BELUM/PV|

### Controls, status bar, streaming/recording
|71|Controls: Start Streaming merah+Manage Broadcast, Start Recording, Studio Mode, Settings, Boost\|Refresh\|Account, Pause LIVE, ⭐Replay Buffer dari Controls|VISUAL_AUDIT; [W]|ADA kecuali replay|
|72|Pause LIVE lokal/Lanjutkan LIVE: mute semua + layar jeda top-most 16:9 1280x720 / 9:16 720x1280, koneksi tetap; bukan pause server|[W] v1.6.8|ADA, LAPTOP saat LIVE|
|73|Status bar: ●Offline kiri; kanan Target 6000kbps·60FPS, Drops 0, CPU 0%, GPU 0%, Sign In merah, gear; ⭐CPU/GPU belum terbaca tampil — bukan 0% palsu, FPS Preview/Program/Encoder terpisah|VISUAL_AUDIT; [W] v1.6.7|BEDA/PV|
|74|Recording MP4/MKV/FLV folder/format/bitrate; ⭐Replay Buffer/Instant Clip 15/30/60/120s Settings>Output/hotkey|[U]; [W] v1.6.3|BEDA: AUDIT MP4 saja|
|75|Encoder hardware NVENC/AMF/QSV/HW→software, ⭐Auto-Adapt tangga 1080p60→1080p30→720p60→720p30→480p30, bitrate 1080p60 9000kbps/1440p 11000/4K 12000/30FPS 75%, ABR floor 50%, QSV preset quality, ByteVC0 veryfast, NVENC p4 VBR+AAC 256kbps, tier High/Balanced/LowSpec, CPU H.264 opsional|[W] v1.6.7; [U] highlights|BEDA besar: AdiStudio OpenH264 software 720p30; 1080p60 BELUM|
|76|LIVE Diagnostics: bitrate keluar/FPS/dropped, Help>LIVE Diagnostics>Copy report, riwayat; ⭐Help>Open Error Log/Open Log Folder s.d. 20 log|[U]; [W]|BEDA/PV|
|77|⭐Auto-Scene Switcher Tools: berdasarkan aplikasi/judul jendela aktif; preset plugin Auto-Scene|[W] v1.6.3/v1.6.4|BELUM/PV|
|78|⭐Remote: Mobile Web Remote /remote QR Wi-Fi sama (scene/mute/record/replay/soundboard), Local Remote Control API HTTP+WebSocket token Tools>Remote Control API|[W] v1.6.4/v1.6.3|BELUM/PV|
|79|⭐Local Plugins Manager sandbox folder plugins/ overlay HTML/tema CSS/preset, anti path-traversal blokir .dll/.exe, contoh plugin jam|[W] v1.6.4|BELUM/PV|

### Virtual camera, mobile cast, media, extension
|80|Virtual Camera: Tools>Start OBS Virtual Camera (Program) driver OBS terpisah, audio dipilih terpisah; ⭐OBS Virtual Cam portrait 720x1280/1080x1920@30FPS|[U]; [W] v1.6.5|BEDA: AdiStudio MFCreateVirtualCamera Win11 sendiri; LAPTOP|
|81|Extension Hub Tools offline install komponen+restart: Mobile Casting, Viewer Wishes, ⭐camera/capture card support install/remove (dev), Face AR Pack|[U]; [W]|BELUM/PV sebagai hub|
|82|Mobile Cast iPhone Wi-Fi AirPlay Control Center>Screen Mirroring (Bonjour), Android Wi-Fi via TikTok casting, USB data cable approve, Install USB Driver (1x), satu receiver, rotasi+audio cek record|[U]|BEDA: AdiStudio RTMP ingest saja|
|83|⭐5 popup HP terpisah: Android USB, Android Wi-Fi, Direct USB Webcam Android 14+, Cast iPhone USB, Cast iPhone AirPlay; Kamera & Perangkat (dulu Kamera & HP/Camera & Phone), cek Bonjour+tombol Putuskan, belum diuji iPhone fisik|[W] v1.6.8/v1.6.7|BELUM/LAPTOP|
|84|⭐Phone Camera USB scrcpy v5.1 terbundel: USB Debugging, pilihan lensa/rotasi/mirror/Mic HP USB/Direct USB Webcam Android14+/iPhone; Tools>Launch scrcpy 1-klik; auto-rotation Portrait/Landscape BT.709, dedup audio monitoring|[W] v1.6.5/v1.6.4; [U] highlights|BELUM/LAPTOP|
|85|Media: hardware decoding, loop, volume; format luas via engine (AdiStudio sempit)|[U]|BEDA|

### Performa/klaim, installer/update, hotkeys, alur
|86|Klaim: Rust egui/eframe + MediaSDK resmi v1.41.2 headless tanpa stream key, hemat CPU/GPU/RAM vs Electron, preview 60FPS, VU 60FPS, binary [W] 15.15MB Setup 27.10MB Portable 21.91MB 147 file, 274 tes Rust+206 Bridge clippy 0 warning (v1.6.8); catatan jujur perangkat fisik+Dual Output belum verifikasi|[W] README|BEDA: AdiStudio tanpa MediaSDK, installer ~4.7MB, RAM LAPTOP|
|87|Installer Setup.exe shortcut Desktop/Start Menu Install Now, Portable.zip, SHA256SUMS.txt, VirusTotal 0/69-0/64-0/60, Engine Setup Download v1.41.2 verifikasi MD5+Authenticode, .runtime dipakai ulang upgrade, .userdata login/scene aman, logo ico 6 ukuran taskbar/Add-Remove|[W]; [U] install|BEDA: AdiStudio NSIS per-user tanpa engine download; portable+SHA256+VT PV|
|88|Hotkeys assignable Settings>Hotkeys/Pintasan: stream/record/transisi/mute mic/desktop/preview/source visibility/lock/edit, daftar memanjang dinamis; bawaan 1–9 scene, arrow nudge, Shift/Alt drag, Ctrl+Shift+L, Ctrl+H highlight, Ctrl+0 skala; ⭐issue minta hotkey mute/unmute global+suara efek Discord|[U]; [W] issue#2|BEDA: AUDIT Ctrl+1-9/R/Shift+L/P/D/Delete; global+assignable PV|
|89|Alur pakai [U]: 1 download Setup+SHA256 cocokkan 2 tutup app run Setup Engine Setup selesai 3 Sign in pilih Landscape/Portrait Scenes klik + Sources Game/Window Capture 4 cek Desktop+Mic mixer record pendek cek suara/crop/overlay 5 Manage Broadcast judul/kategori Start Streaming. [W]: install→Engine Download v1.41.2→QR/Browser Login→atur Scene→LIVE; upgrade timpa folder lama .runtime/.userdata aman backup JSON opsional|[U] Set up; [W] install|BEDA alur engine/key|
|90|Issues relevan: GPL source/LICENSE hilang+SHA256 v1.6.3 mismatch+unsigned; live room rejected 10011 params error; canvas bug portrait saja landscape aman; Linux version request; game/window capture bawah kepotong saat LIVE [U] issue#11|[W] issues; [U] issues|Catatan risiko, bukan fitur|

Total inventaris: **90 baris item** (banyak baris memuat sub-item; ±180 sub-fitur terpisah).

## 2. Bahan penunjang GitHub open source per gap (lawful)

Aturan: MIT/Apache/BSD/0BSD boleh depend/adaptasi dengan notice; **GPL/AGPL tidak boleh disalin ke AdiStudio MIT/Apache** — hanya observasi konsep/fakta antarmuka, tulis ulang sendiri. Lisensi verifikasi ulang saat pin versi.

| Gap | Repo penunjang | Lisensi persis | Boleh dipelajari/diadaptasi |
|---|---|---|---|
|Semua UI/scene/source/mixer konsep|obsproject/obs-studio https://github.com/obsproject/obs-studio|GPL-2.0-or-later|**Jangan salin kode.** Konsep UX scene/source/filter/hotkey saja|
|Referensi awal sendiri|hayzeedsukacuking/tiktok-studio-lite https://github.com/hayzeedsukacuking/tiktok-studio-lite|GPL-3.0-only+NOTICE|**Jangan salin kode/aset.** Observasi fitur/screenshot; salin = AdiStudio wajib GPL+source+atribusi|
|Referensi awal binary|wans-studio/... https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev|Klaim GPL-3.0-only, LICENSE/NOTICE hilang di repo|Observasi saja; binary tertutup bukan sumber kode|
|Chat/gift/follow/like/viewer|PirateTok/live-rs https://github.com/PirateTok/live-rs|0BSD (keluarga PirateTok)|Kandidat depend/spike Rust tanpa signing server — verifikasi klaim; tetap unofficial ToS risk|
|Chat/gift|zerodytrash/TikTok-Live-Connector https://github.com/zerodytrash/TikTok-Live-Connector|AGPL-3.0|**Jangan depend/salin.** Nama event/wire-format facts saja|
|Chat/gift|isaackogan/TikTokLive (modified AGPL, EulerStream signing)|AGPL-3.0 termodifikasi|**Jangan salin/depend.** Referensi perilaku saja; jangan kirim sesi ke signer pihak ketiga|
|Mobile Android USB/Wi-Fi, phone camera|Genymobile/scrcpy https://github.com/genymobile/scrcpy|Apache-2.0|Boleh bundel/jalankan binary resmi+notice; pelajari --video-source=camera, audio, TCP/IP. Ini jalur persis [W] scrcpy v5.1|
|Capture WGC/DXGI|NiiightmareXD/windows-capture (MIT), microsoft/windows-rs (MIT OR Apache-2.0)|MIT / MIT OR Apache-2.0|Depend lawful; BitBlt/no-yellow-border tulis sendiri via Win32|
|Kamera/capture card|nokhwa (Apache-2.0), shiguredo/video-device-rs (Apache-2.0)|Apache-2.0|Depend; format/FPS enumeration|
|Audio WASAPI/per-app/ducking/EQ|HEnquist/wasapi-rs (MIT), cpal (Apache-2.0, tanpa ASIO), rubato (MIT OR Apache-2.0)|MIT/Apache|Depend; DSP gate/comp/limiter/EQ tulis sendiri (koefisien biquad fakta umum)|
|Encoder HW 1080p60|windows-rs+Media Foundation OS; openh264-rs BSD-2-Clause|MIT OR Apache / BSD-2|MF hardware MFT QuickSync/NVENC/AMF via API OS; x264 GPL **jangan salin/link**|
|Browser source|tauri-apps/wry (MIT OR Apache-2.0) WebView2|MIT OR Apache|Opsi terisolasi lawful, tapi RAM besar — tradeoff vs Edge headless sekarang|
|Virtual camera|OBS Virtual Camera bagian obs-studio GPL-2.0-or-later|**Jangan bundel/salin driver GPL** ke MIT; jalur MFCreateVirtualCamera Win11 AdiStudio sudah benar|
|RTMP/ingest/YouTube double|harlanc/xiu subcrate rtmp (MIT), fishloa/rust-broadcast (MIT OR Apache-2.0)|MIT|Depend/adaptasi publish+ingest; YouTube RTMP generik|
|TTS, remote, plugins, replay, multitrack, auto-scene|Windows SAPI/Win32 via windows-rs; tiny-skia BSD-3, cosmic-text MIT OR Apache|MIT OR Apache/BSD|Tulis sendiri: SAPI COM, HTTP/WS lokal token, sandbox plugin tanpa DLL, ring buffer replay, muxer multi-track|
|Face beauty/AR, chroma/LUT|image-rs/image MIT OR Apache, resvg MIT OR Apache (versi modern)|MIT OR Apache|Filter pixel tulis sendiri; model AR jangan ambil aset berlisensi tak jelas|

## 3. Checklist 100% final

Belum boleh klaim 100% sebelum semua bersih. **A = bisa dibuktikan di server/CI, B = hanya laptop/akun Ximena.**

A: [ ] 90 baris di atas masing-masing ADA dengan screenshot+tes, atau dinyatakan beda jujur di UI/README; [ ] transisi Slide/Swipe/Fade-to-Color; [ ] sharpen/rounded/border; [ ] audio filters lengkap+expert+ducking+multitrack; [ ] soundboard 12+custom mp3/ogg/flac; [ ] chatbox/counter/timer/templates/open-preview/search source; [ ] Welcome bahasa+skala+font+Tutorial+tab Pembaruan+update checker; [ ] Goody Bag lokal+pin comment+viewer list+TTS+LIVE Summary+preset CSS; [ ] replay buffer+auto-scene+remote QR/API+plugins+ReaStream; [ ] import OBS/Streamlabs/.ttls+export bundle+redaksi token; [ ] hotkey assignable+global mute; [ ] record MKV/FLV; [ ] encoder HW/1080p60 atau klaim diturunkan jujur; [ ] portable+SHA256SUMS; [ ] cargo test+MSVC build+installer+Wine screenshot tanpa tofu/overlap; [ ] audit lisensi Cargo.lock nol copyleft, THIRD_PARTY_NOTICES lengkap.

B (laptop/akun Ximena saja): [ ] install di laptop kentang RAM/CPU idle/preview/LIVE; [ ] WGC display/window/game, webcam/capture card HDMI, WASAPI mic/desktop/per-app; [ ] QR scan+browser login+switch account; [ ] Manage Broadcast create room eligibility+judul/kategori/tag; [ ] LIVE nyata chat/gift/follow/like/viewer/chat send/alert/wishes/pin/goody bag/highlight/boost; [ ] Pause LIVE saat LIVE; [ ] Dual LIVE dua orientasi+YouTube double; [ ] mobile cast Android USB/Wi-Fi+scrcpy phone camera+iPhone AirPlay/USB; [ ] virtual camera muncul di Camera/Chrome/Zoom; [ ] browser source widget nyata; [ ] multi-guest/goody bag resmi bila eligible; [ ] sesi panjang stabil+diagnostics copy report.

Kesimpulan jujur saat ini menurut AUDIT: inti studio+platform wiring sudah banyak, tapi item ⭐ di atas membuat klaim "sama persis 100%" **belum** sah.

## Status fase 1.0.2 (2026-12-25)

Per item yang sebelumnya BELUM/BEDA (detail bukti di AUDIT.md +
RESEARCH_102.md):

- PERSIS TERBUKTI (server): Web Remote/API token; Plugins lokal +
  contoh clock; Replay buffer; Auto-scene (logika); Multi-track MKV;
  Record MKV/FLV; Import OBS/Streamlabs/.ttls; YouTube double RTMP
  (tes lokal); Pro-audio expert + ducking; Pin comment + viewer
  list (lokal dari event nyata); Preset CSS + Chatbox/Counter
  source; Guest feed RTMP.
- ADA TAPI BEDA: Face AR (deteksi bawaan tanpa model ML, akurasi di
  bawah MediaPipe); ReaStream (format/port Cockos tidak
  terdokumentasi publik, receiver UDP sendiri); scrcpy (dijalankan
  bila terinstal user, belum dibundel) / AirPlay (receiver GPL
  tidak dibundel); Multi-guest platform (tidak ada endpoint invite
  lawful terverifikasi); Boost (handoff web resmi); Viewer Wishes
  (lokal, bukan gift bar resmi); Signing (endpoint terproteksi bisa
  menolak); Metadata mid-live (tidak terdokumentasi); Audio browser
  source (media element saja); Hardware encoder MF (compile
  terbukti, GPU nyata laptop); Backend MF media (compile saja);
  TTS (SAPI Windows, server tanpa engine = error jujur).
- HANYA LAPTOP-AKUN: semua verifikasi hardware/akun/LIVE nyata
  (lihat AUDIT.md). Bar 100% BELUM tercapai; jangan klaim/kabari
  sebagai 100%.

## Status fase 1.0.3 (2026-12-25)
Closed/proven on server: Face AR ML YuNet+tract landmarks,
ReaStream official VST2 host helper (own test plug-in PCM proof),
scrcpy v5.2 bundled with notice pack, Browser WebAudio-only audio,
TTS fallback voice, MF transform unit tests + GPU probe UI,
Self-Test/Diagnostics + LAPTOP_TEST.md.
Still different (fresh evidence RESEARCH_103_*.md): Boost in-app
purchase, official Viewer Wishes gift-bar publish, signing-
protected write endpoints, multi-guest invite, mid-live metadata,
ReaStream UDP packet format, cross-origin media-element audio.
Laptop/account verification NOT yet passed. 100% NOT claimed.

## Status fase 1.0.4 (2026-12-25, RESEARCH_104_PLATFORM.md)
- ReaStream: receiver native UDP 58710 (MRSR 47B header, identifier
  default/max31, planar f32, sblocklen<=1200, jitter buffer,
  resample 48k, MIDI mRSR counted not synthesized, bind/firewall
  error jujur). Server: unit parse + datagram->jitter->mixer peak
  terbukti; UDP send loopback diblokir sandbox (EPERM) jadi tes
  socket asli ignored + DAW asli tetap laptop.
- LIVE Goal resmi: goal/commit (status 2/4, maks 3 subgoal),
  goal/pin, goal/get, UI Extras (buat/pin/cancel/refresh, state).
  Fakta payload Projecto-9x MIT saja. Server: unit payload/parse;
  penerimaan akun/region/signing belum terbukti live.
- Metadata mid-live: judul via POST room/update_room {title,
  room_id} jalur pertama + verifikasi room/info; kategori/topik
  tetap best-effort lama. Belum terverifikasi akun.
- Handoff panel LIVE Studio resmi via Stream Deck localhost
  (promote/viewerwishes/co-host/multi-guest/livegoal,
  action_emit parameterless, code -1 = eligibility ditolak).
  Server: mock Socket.IO loopback TCP terbukti; Studio asli
  laptop. Boost purchase native, Viewer Wishes gift bar native,
  multi-guest invite native tetap beda.
- Signing: tidak ada signer clean-room; read-path tanpa signer +
  msToken sesi sendiri saja, didokumentasikan UI/README.
Laptop/account verification NOT yet passed. 100% NOT claimed.
