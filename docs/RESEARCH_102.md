# AdiStudio — Research Fase 1.0.2

Tanggal riset: 25 Desember 2026 (WIB).
Metode: web search + fetch halaman primer (Cockos, Genymobile/GitHub, UxPlay/RPiPlay,
PirateTok/docs.rs, TikTok Help, Microsoft Learn, OpenCV Zoo, Sonos tract, rustface).
Tidak ada kode yang diubah oleh riset ini; file ini satu-satunya output.

## Batasan yang dipakai (dari Ximena)

- Target: sama persis referensi `wans-studio/tiktok-studio-rust---by-jiwandev` +
  upstream `hayzeedsukacuking/tiktok-studio-lite`.
- Bahan GitHub open source penunjang: lisensi dicek satu-satu sebelum dipakai.
- Unofficial boleh asal bukan ilegal; hanya akun sendiri; tanpa bypass
  eligibility/paywall; tanpa credential harvesting; session tidak ke pihak ketiga.
- "Bisa ditutup lawful" = ada jalur yang (a) lisensinya jelas untuk dibundel/dipakai,
  (b) tidak melanggar batasan di atas. Risiko ToS platform (mis. akun dibatasi)
  dicatat terpisah dari ilegalitas — unofficial ≠ ilegal, tapi juga ≠ aman dari ban.
- "Beda permanen" = berdasarkan bukti publik saat ini tidak ada jalur lawful yang
  terverifikasi; menutupnya butuh izin pemilik protokol, capture traffic akun sendiri
  + review legal, atau perubahan lisensi. Bukan berarti mustahil selamanya.

## Catatan lisensi referensi itu sendiri (penting untuk semua bundling di bawah)

- Upstream `hayzeedsukacuking/tiktok-studio-lite` berlisensi **GPL-3.0-only**
  (`license = "GPL-3.0-only"` di workspace Cargo.toml).
  Bukti: https://github.com/hayzeedsukacuking/tiktok-studio-lite/commit/fa6c96d0f8d17d0f64f4e64f5b989a23b2a63b97
- Repo `wans-studio/tiktok-studio-rust---by-jiwandev` juga mengklaim GPL-3.0-only,
  tetapi ada issue terbuka soal source/LICENSE/NOTICE yang hilang di repo itu
  (binary dirilis tanpa corresponding source di repo).
  Bukti: https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/4
- Konsekuensi: selama AdiStudio adalah turunan upstream tersebut, AdiStudio sendiri
  **GPL-3.0-only**, bukan MIT/Apache. Pertanyaan "bisakah komponen X dibundel ke app
  MIT/Apache" di bawah tetap dijawab apa adanya, tapi untuk AdiStudio yang sebenarnya
  komponen GPL justru kompatibel (dengan kewajiban source), sedangkan komponen
  MIT/Apache/BSD/0BSD juga kompatibel masuk ke GPL. Yang tidak boleh: menutup source
  AdiStudio atau mengklaimnya MIT/Apache sambil memakai kode upstream GPL.

---

## 1. ReaStream (Cockos) — protokol UDP / packet format / port / identifier

### Bukti yang ditemukan

- ReaStream adalah plug-in VST milik Cockos, bagian dari ReaPlugs VST FX Suite
  (gratis, "freely usable", "portable", tanpa copy protection; copyright
  Cockos Incorporated 2006–2016; rilis standalone terakhir v2.36, 2 Jan 2016).
  Fungsi resmi yang didokumentasikan Cockos hanya tiga baris: streaming audio
  dan/atau MIDI host-ke-host lewat segmen LAN, bisa beda host software di tiap ujung,
  mendukung **UDP broadcast** one-to-many.
  Bukti: https://www.reaper.fm/reaplugs/
- **Identifier**: sender dan receiver harus memakai string identifier yang sama
  persis (mis. `default`, `Reaper`, `OBS-MIX`); sender memilih tujuan
  (local broadcast / IP tertentu), receiver memilih "Receive audio/MIDI".
  Ini terdokumentasi di banyak panduan pengguna, bukan di spec protokol Cockos.
  Bukti: https://woodley.biz/zoom/connectingreapertoobs.php ,
  https://www.knuckledustermusic.com/blog/reastream ,
  https://sekin.in/reastream-and-obs-how-to-route-reaper-audio-for-live-streaming/
- **Port**: tidak ditemukan dokumentasi publik Cockos maupun sumber tepercaya yang
  menyebut nomor port UDP ReaStream. Pencarian khusus port tidak menghasilkan bukti
  yang bisa dikutip. **Jangan hardcode nomor port dari ingatan/tebakan.**
- **Packet format**: tidak ditemukan spec publik (header, urutan byte, encoding
  sample, framing MIDI, sequence/timestamp) dari Cockos, dan tidak ditemukan
  implementasi receiver open source yang kredibel di GitHub dari pencarian ini
  (hasil pencarian "ReaStream receiver open source" hanya mengembalikan panduan
  memakai plug-in VST resmi di OBS/DAW, bukan implementasi protokol).
- Lisensi: ReaPlugs adalah **freeware proprietary Cockos**. Halaman resmi bilang
  "freely usable" dan "portable (copy installed files and run)", tetapi tidak ada
  teks lisensi yang memberi hak redistribusi binary di dalam installer produk lain,
  dan tidak ada source. Jadi membundel `reastream-standalone.dll` ke installer
  AdiStudio **tidak punya dasar lisensi tertulis** yang ditemukan.

### Kesimpulan item 1: BEDA PERMANEN (sebagai receiver native), ada jalur lawful parsial

- Format paket ReaStream adalah **proprietary Cockos dan tidak terdokumentasi
  publik** berdasarkan bukti yang ada; tidak ada receiver open source berlisensi
  jelas yang bisa diambil. Mengklaim sebaliknya = tanpa bukti.
- Jalur lawful yang tersedia sekarang:
  1. **Host VST**: AdiStudio memuat plug-in ReaStream resmi yang **diinstal sendiri
     oleh user** dari Cockos (seperti OBS memuatnya sebagai VST 2.x filter).
     AdiStudio tidak mendistribusikan binary Cockos. Ini menutup fungsi
     "terima audio dari DAW via ReaStream" secara fungsional, tapi UX-nya beda:
     user harus install ReaPlugs dulu dan mengatur identifier di UI plug-in.
  2. **Alternatif protokol terbuka** untuk fungsi yang sama (audio LAN): bukan
     ReaStream, jadi tidak "sama persis" di level interoperabilitas dengan DAW
     yang sudah terlanjur memakai ReaStream.
- Jalur yang **tidak** diambil tanpa review legal terpisah: reverse-engineering
  format paket dari capture traffic sendiri untuk interoperabilitas. Di beberapa
  yurisdiksi RE untuk interoperabilitas dilindungi, di tempat lain dibatasi
  ToS/EULA plug-in; riset ini tidak menemukan EULA ReaPlugs yang bisa dikutip,
  jadi tidak diklaim lawful maupun ilegal — statusnya **belum terverifikasi**,
  dan karena itu tidak dipakai sebagai dasar menutup gap.

---

## 2a. scrcpy (Genymobile) — bundel/launch phone camera + audio + WiFi, adb

### Bukti

- Lisensi **Apache-2.0** (Copyright 2018 Genymobile; 2018–2026 Romain Vimont).
  Repo resmi satu-satunya: https://github.com/genymobile/scrcpy
- Fitur resmi: mirror Android via USB atau TCP/IP; **audio forwarding Android 11+**;
  **camera mirroring Android 12+** (`--video-source=camera`, dan mode kamera
  mengalihkan audio source ke microphone kecuali `--no-audio`); contoh resmi
  merekam kamera 1920x1080 + mic ke MP4. Android minimum API 21 (5.0).
  Bukti: https://github.com/genymobile/scrcpy (README v5.1)
- **adb wajib**: scrcpy mendorong server Java kecil ke device lewat adb dan
  menjalankannya sebagai shell; tidak ada app permanen terinstal, tidak perlu root,
  tapi **USB debugging harus aktif** (atau wireless debugging ter-pairing).
  Paket Windows resmi sudah membundel adb. Di Android 11 audio butuh device
  unlocked saat start.
  Bukti: https://www.devpik.com/open-source/scrcpy ,
  https://droid-developers.com/scrcpy-mirror-control-android-pc/
- **WiFi**: `scrcpy --tcpip` sekali saat kabel terhubung (adb dialihkan ke TCP/IP),
  atau pairing wireless debugging (`adb pair IP:port`) lalu `scrcpy -e`.
  Bukti: https://droid-developers.com/scrcpy-mirror-control-android-pc/
- **Webcam sink hanya Linux (V4L2)**: `--v4l2-sink` tidak ada di Windows.
  Di Windows scrcpy menampilkan window sendiri / merekam ke file; tidak ada
  virtual camera resmi. Bukti: https://github.com/genymobile/scrcpy ,
  https://www.devpik.com/open-source/scrcpy
- Lisensi adb/platform-tools: komponen Android Open Source Project berlisensi
  **Apache-2.0** (dengan komponen MIT/BSD; NOTICE.txt wajib disertakan).
  Bukti: https://deepwiki.com/mitmproxy/android-unpinner/8.2-licensing ,
  https://git.mavaratech.com/appsan-libs/appsan-sdk/-/blob/v0.3.9/adb/win/NOTICE.txt
  Catatan: Android SDK License Agreement membatasi redistribusi SDK secara umum,
  tetapi menyatakan komponen berlisensi open source diatur oleh lisensi open
  source-nya sendiri. Bukti:
  https://android.googlesource.com/platform/tools/adt/idea/+/04e19e3e752fa81301fdfe04e2dfe1dad88d4259/android/testData/sdk20-stub/platform-tools/source.properties
- Dependensi binary scrcpy Windows (FFmpeg, SDL3, libusb) punya lisensi masing-masing
  (FFmpeg umumnya LGPL/GPL tergantung build). **Belum diverifikasi build persis
  yang dibundel rilis resmi** — wajib cek file lisensi di dalam zip rilis sebelum
  redistribusi; jangan berasumsi seluruh zip Apache-2.0.

### Kesimpulan item 2a: BISA DITUTUP LAWFUL (sebagai proses terpisah)

- Bundel scrcpy + adb sebagai **executable terpisah** yang di-launch AdiStudio
  (subprocess, argumen CLI) adalah lawful di bawah Apache-2.0 dengan syarat:
  sertakan LICENSE + NOTICE scrcpy dan adb, dan verifikasi lisensi FFmpeg/SDL
  di build yang dibundel. Ini juga kompatibel dengan AdiStudio GPL-3.0-only.
- Syarat user yang tidak bisa dihilangkan: Android 12+ untuk kamera, 11+ untuk
  audio, USB debugging/wireless pairing aktif, satu kali colok kabel untuk
  `--tcpip` (atau pairing code). Ini beda UX dari casting bawaan referensi,
  tapi bukan beda permanen secara hukum.
- Beda teknis yang tersisa di Windows: karena tidak ada V4L2 sink, AdiStudio
  harus menangkap window scrcpy (window capture) atau membaca stream/file
  rekaman — bukan menerima frame langsung sebagai virtual camera. Kualitas/
  latency jalur window-capture perlu diuji di laptop, tidak diklaim di sini.

## 2b. AirPlay receiver open source (UxPlay / RPiPlay) — lawful dibundel?

### Bukti

- **UxPlay: GPLv3** (atau versi lebih baru), sebagian subdirektori `/lib`
  LGPLv2.1+. Turunan dari RPiPlay → AirplayServer/shairplay/playfair.
  Berjalan di Linux/macOS/Unix dan juga Windows; memakai GStreamer untuk render.
  Bukti: https://raw.githubusercontent.com/feiser2016/UxPlay/master/README.md
  (mirror README; repo resmi https://github.com/FDH2/UxPlay)
- **RPiPlay: GPL-3.0**, khusus Raspberry Pi (OpenMAX); komponen lib-nya
  LGPLv2.1+, playfair GPL. Bukti: https://awesome.ecosyste.ms/projects/github.com%2FFD-%2FRPiPlay ,
  https://raw.githubusercontent.com/alexeyavb/RPiPlay/master/README.md
- Peringatan dari proyeknya sendiri: library FairPlay pihak ketiga yang dipakai
  **status legalnya tidak jelas** ("The legal status of that library is unclear"),
  dan kode ditujukan untuk edukasi; tanggung jawab hukum lokal ada di user.
  Bukti: README RPiPlay/UxPlay di atas.
- Aturan agregasi GPL: program-program terpisah yang didistribusikan bersama
  (aggregate) tidak saling mengontaminasi lisensi; yang mengontaminasi adalah
  linking/penyatuan dalam satu program. Komunikasi lewat pipe/socket/CLI adalah
  mekanisme antar-program terpisah. Bukti (ringkasan FSF FAQ):
  https://proj.goldencode.com/projects/harness/wiki/License

### Kesimpulan item 2b: BISA LAWFUL DENGAN SYARAT BERAT; TIDAK BERSIH

- Ke app **MIT/Apache**: menautkan (link) kode UxPlay/RPiPlay ke dalam binary
  AdiStudio = **tidak lawful** mempertahankan MIT/Apache; hasil gabungan wajib
  GPLv3. Membundel UxPlay sebagai **executable terpisah** (aggregate, komunikasi
  CLI/socket) = lawful secara lisensi GPL, dengan kewajiban: sertakan teks GPL,
  copyright notice, dan **corresponding source UxPlay** (atau tawaran tertulis)
  untuk binary yang didistribusikan, tanpa membatasi hak user atas bagian GPL itu.
- Ke AdiStudio yang sebenarnya (**GPL-3.0-only**): kompatibel penuh, kewajiban
  source yang sama tetap berlaku untuk bagian UxPlay.
- Risiko yang tidak hilang oleh lisensi GPL: **FairPlay** — implementasi key
  exchange Apple yang status legalnya diakui tidak jelas oleh proyeknya sendiri,
  plus trademark AirPlay milik Apple (tidak boleh mengklaim sertifikasi/afiliasi).
  Jadi ini bukan "bersih lawful" seperti scrcpy; ini "lawful menurut lisensi
  open source-nya, dengan risiko IP Apple yang belum teruji". Keputusan memakai
  harus sadar risiko itu, dan GStreamer di Windows menambah bobot installer
  besar untuk laptop kentang (belum diukur; jangan klaim ringan).

---

## 3. TikTok multi-guest / co-host — endpoint unofficial lawful akun sendiri

### Bukti

- Referensi endpoint publik paling lengkap yang ditemukan (PirateTok Wiki)
  hanya mencantumkan untuk co-host/multi-guest:
  - `GET /webcast/cohost/cohost_checkpoint/` — eligibility/checkpoint state.
  - `GET /webcast/linkmic_multi_guest/webapp/audience_room_enter_backup/` —
    probe web client saat browsing; interpretasinya pun dinyatakan belum pasti.
  Tidak ada endpoint invite/apply/permit/kick/mute yang terdokumentasi sebagai
  kontrak terverifikasi. Bukti: https://piratetok.rosint.org/wiki/indexes/endpoints.html
- Yang terdokumentasi adalah **event masuk** link-mic (signalling yang diterima
  client): `WebcastLinkMicMethod`, `WebcastLinkMessage` (invite/reply/create/
  enter/leave/kick_out/mute/cohost_list_change…), `WebcastLinkLayerMessage`,
  termasuk field RTC (`rtc_app_id`, `rtc_join_channel`, `access_key`) — dan
  dokumentasinya sendiri bilang subtype numeriknya harus diverifikasi ke sesi
  live sebelum diandalkan. Menerima event ≠ bisa mengirim aksi host.
  Bukti: https://ttl.docs.isaackogan.com/events/battles-and-cohosting/
- Layanan pihak ketiga yang menjual "cohost invite" untuk akun terhubung memang
  ada (mis. tool MCP berbayar `POST /v1/account/live/cohost`), tetapi itu
  mengharuskan session akun sendiri lewat pihak ketiga → **melanggar batasan
  Ximena** (session tidak ke pihak ketiga), jadi bukan jalur yang diterima.
  Bukti keberadaannya: https://glama.ai/mcp/connectors/com.tikultra.mcp/tik-ultra-tik-tok-and-tik-tok-shop-public-data-mcp/tools/tikultra_account_live_cohost
- Fitur resminya sendiri ada di app mobile (Multi-guest → Invite/Apply/Accept,
  audio/video join), dengan eligibility akun. Bukti:
  https://blog.push.fm/10071/tiktok-live-multi-guest-get-started/

### Kesimpulan item 3: BEDA PERMANEN berdasarkan bukti publik saat ini

- Tidak ada endpoint unofficial multi-guest/co-host (invite, terima request,
  permit, kick, layout, RTC join sebagai host desktop) yang terdokumentasi publik
  sebagai kontrak terverifikasi dan bisa dipakai hanya dengan session akun sendiri
  dari desktop. Yang ada hanya checkpoint eligibility + event masuk.
- Menutupnya akan butuh capture traffic resmi akun sendiri + reverse-engineering
  signalling + RTC — itu wilayah yang belum terverifikasi lawful/ToS-nya di riset
  ini dan berisiko pembatasan akun; tidak diklaim bisa. Jalur pihak ketiga
  ditolak oleh batasan session. Jadi: tampilkan state co-host dari event masuk
  (read-only) bila ada, aksi host multi-guest tetap beda permanen sampai ada
  bukti endpoint baru.

---

## 4a. Boost / Promote purchase — endpoint desktop

### Bukti

- Promote/Boost LIVE adalah produk resmi TikTok: goal "Boost LIVE" (LIVE views /
  LIVE followers), syarat **18+ dan minimal 1.000 followers** untuk promote LIVE,
  durasi minimum ±30 menit, pembayaran via Coins/kartu/e-wallet/Promote balance/
  Ads Manager balance/GMV Pay tergantung region.
  Bukti: http://app.getcloudrealm.com/guides/tiktok-promote-live ,
  https://www.zolyp.com/blog/tiktok-promote
- Ada permukaan **web resmi**: `tiktok.com/promote` / `tiktok.com/promote/web/main`
  untuk membuat order dari komputer. Bukti: https://adctrl.ai/blog/does-tiktok-promote-work/ ,
  https://www.postreadygo.com/blog/how-to-promote-a-tiktok-video
- Tidak ditemukan endpoint purchase desktop unofficial yang terdokumentasi publik
  (PirateTok endpoint reference tidak mencantumkan promote/boost purchase;
  yang ada hanya wallet/diamond: `/webcast/wallet_api_tiktok/wallet/info/`,
  `/webcast/diamond/iap_list/`, dsb.). Bukti:
  https://piratetok.rosint.org/wiki/indexes/endpoints.html

### Kesimpulan item 4a: BISA DITUTUP LAWFUL VIA PERMUKAAN RESMI; native in-app = beda

- Lawful dan tanpa bypass eligibility/paywall: tombol Boost di AdiStudio membuka
  **Promote web resmi TikTok** (browser / webview ke domain TikTok, session tetap
  di TikTok, pembayaran di halaman TikTok). Eligibility (1.000 followers, 18+,
  region, review iklan) tetap diputuskan TikTok — sesuai batasan.
- Pembelian native di dalam UI AdiStudio (endpoint unofficial, memegang payment
  flow sendiri) = **beda permanen** berdasarkan bukti: tidak ada endpoint publik
  terverifikasi, dan meniru flow pembayaran adalah wilayah paywall/eligibility
  yang dilarang batasan Ximena untuk di-bypass.

## 4b. Viewer Wishes — official gift bar endpoint

### Bukti

- Viewer Wishes adalah fitur resmi LIVE Studio: 2–6 pilihan konten, masing-masing
  diikat ke Gift berbeda, poin update real-time, **Gift bar** vertikal (gaming/
  landscape) atau horizontal (portrait Group LIVE), disiapkan sebelum LIVE lalu
  "Start now" saat LIVE aktif. Bukti:
  https://www.tiktok.com/live/studio/help/article/Boost-viewer-engagement/Viewer-Wishes-Let-viewers-support-the-content-they-want-to-see?lang=en
- Tidak ditemukan endpoint Viewer Wishes (create/start/stop/sync gift bar) di
  referensi endpoint publik PirateTok maupun pencarian lain; yang terdokumentasi
  hanya katalog gift (`GET /webcast/gift/list/`) dan event gift masuk.
  Bukti: https://piratetok.rosint.org/wiki/indexes/endpoints.html

### Kesimpulan item 4b: SEBAGIAN — overlay lokal bisa, gift bar resmi beda permanen

- Bisa ditutup lawful secara fungsional-lokal: AdiStudio menghitung sendiri poin
  dari event gift masuk (jalur PirateTok, item 4c) dan menggambar gift bar
  sendiri di canvas/overlay. Ini meniru tampilan & fungsi untuk penonton AdiStudio,
  tapi **bukan** gift bar resmi TikTok yang tersinkron ke client penonton.
- Mengaktifkan Viewer Wishes resmi dari AdiStudio (endpoint start/sync) =
  **beda permanen** berdasarkan bukti publik; tidak ada kontrak endpoint
  terverifikasi, dan mengarangnya = klaim tanpa bukti.

## 4c. Request signing X-Bogus / X-Gnarly — implementasi open source & PirateTok

### Bukti

- **PirateTok live-rs terverifikasi**: crate `piratetok-live-rs` 0.5.0 di docs.rs
  menyatakan "No signing server, no API keys, no authentication required",
  "Zero signing dependency", 64 tipe event ter-decode, dan **License: 0BSD**.
  Roster penonton butuh session cookies (login-gated) tapi tetap "no signing —
  no msToken, no X-Bogus". Cara kerja: resolve username→room ID via JSON API,
  koneksi WSS langsung, heartbeat protobuf, decode event; `ttwid` anonim
  di-retry/di-rotasi saat `DEVICE_BLOCKED`.
  Bukti: https://docs.rs/crate/piratetok-live-rs/latest ,
  https://piratetok.rosint.org/
- Batas klaim PirateTok: itu jalur **baca event LIVE** (chat/gift/like/join/
  battle/dll.) + room info + roster. Docs.rs tidak mengklaim bisa menulis
  (chat kirim, co-host, promote, wishes, metadata) tanpa signer. Jadi
  "tanpa signer" terverifikasi untuk read-path, **bukan** untuk semua endpoint.
- Implementasi signer open source yang ditemukan:
  - `justscrapeme/tiktok-web-reverse-engineering` — **MIT**, implementasi
    X-Gnarly (dan X-Bogus) versi webmssdk tertentu; versi berubah berkala
    (5.1.x → 5.3.x), artinya signer adalah target bergerak.
    Bukti: https://@github.com/justscrapeme/tiktok-web-reverse-engineering
    (catatan: URL persis dari hasil pencarian; repo yang sama juga dirujuk
    pencarian lisensi sebagai MIT dengan file LICENSE)
  - `spleenish/tiktok-api` — implementasi Python X-Bogus/X-Gnarly/X-Argus dll.,
    **tidak ditemukan lisensi** pada halaman repo hasil pencarian (tidak ada
    field License; disclaimer ToS ada). Tanpa lisensi = hak cipta penuh penulis;
    **tidak boleh menyalin kodenya** ke AdiStudio.
    Bukti: https://github.com/spleenish/tiktok-api
  - `haig233/tiktok-xgnarly-decoded` — encoder/decoder X-Gnarly JS,
    dinyatakan educational/research only; lisensi tidak terverifikasi di riset
    ini, jadi tidak diasumsikan boleh dibundel.
    Bukti: https://@github.com/haig233/tiktok-xgnarly-decoded
- Jalur sign-server pihak ketiga (Euler Stream dll.): `/webcast/im/fetch`
  butuh X-Bogus + X-Gnarly + msToken yang cocok dengan UA/browser params;
  layanan signer menerima request untuk ditandatangani → session/parameter
  akun melewati pihak ketiga → **ditolak batasan Ximena**.
  Bukti: https://www.eulerstream.com/docs/sign-server/custom-sign-servers

### Kesimpulan item 4c: BISA DITUTUP LAWFUL UNTUK READ-PATH; signer = cadangan berisiko

- Pakai PirateTok live-rs (**0BSD**, boleh dibundel ke GPL/MIT/Apache tanpa
  kewajiban atribusi lisensi) untuk chat/gift/like/viewer/battle — tanpa signer,
  tanpa API key, tanpa session ke pihak ketiga. Klaim "tanpa signer" **terbukti**
  untuk cakupan itu.
- Untuk endpoint tulis yang ternyata butuh signing, satu-satunya implementasi
  berlisensi jelas yang ditemukan adalah justscrapeme (**MIT**) untuk X-Gnarly/
  X-Bogus web. Memakainya untuk akun sendiri bukan ilegal per se menurut batasan
  Ximena, tapi ini meniru mekanisme anti-bot TikTok: risiko ToS/pembatasan akun
  nyata, dan versinya cepat basi. Rekomendasi: jadikan cadangan terakhir,
  bukan fondasi; jangan salin spleenish/haig233 tanpa lisensi terverifikasi;
  jangan pakai sign-server pihak ketiga.

## 4d. Metadata mid-live update — endpoint

### Bukti

- Referensi endpoint publik hanya mencantumkan untuk publishing desktop:
  `GET /get_domains/v4/`, `POST /webcast/room/create/` (buat room, dapat RTMP
  URL + stream key), `POST /webcast/room/finish_abnormal/`. Metadata dibaca via
  `GET /webcast/room/info/` (title, viewer, likes, stream URL). **Tidak ada**
  endpoint update title/topik/cover di tengah LIVE yang terdokumentasi.
  Bukti: https://piratetok.rosint.org/wiki/indexes/endpoints.html

### Kesimpulan item 4d: BEDA PERMANEN berdasarkan bukti publik

- Mengubah metadata sebelum LIVE (parameter saat room/create) adalah jalur yang
  ada; mengubahnya **di tengah LIVE** dari desktop tidak punya endpoint publik
  terverifikasi. Jangan mengarang endpoint update; tampilkan metadata read-only
  saat live, dan arahkan perubahan ke permukaan resmi TikTok bila user butuh.

---

## 5. Face detection Rust — rustface vs YuNet+tract vs MediaPipe

### Bukti per kandidat

**rustface (SeetaFace)**
- Lisensi **BSD-2-Clause** untuk kode dan model aslinya; model
  `seeta_fd_frontal_v1.0.bin` ada di repo; deteksi cascade funnel-structured
  real-time multi-view (frontal). Pure Rust, tanpa runtime ONNX/TFLite.
  Bukti: https://github.com/atomashpolskiy/rustface ,
  https://raw.githubusercontent.com/atomashpolskiy/rustface/master/README.md
- Kelemahan: proyek tua (crate 0.1.7), frontal saja, tanpa landmark 5 titik,
  ukuran model & akurasi modern tidak terverifikasi di riset ini — jangan klaim
  angka. Kualitas untuk auto-frame/face-tracking perlu uji sendiri.

**YuNet (OpenCV Zoo) + tract**
- Model YuNet **MIT** (Copyright Shiqi Yu), file
  `face_detection_yunet_2023mar.onnx` **232.589 byte** (±233 KB; varian int8
  ±100 KB), deteksi + 5 landmark. Bukti:
  https://tech.swallow-incubate.com/en/liveness/yunet-sface-model-files/ ,
  https://socket.dev/npm/package/counterlure-cli/overview/0.8.1
  Catatan: sebagian sumber sekunder salah menulis Apache-2.0 untuk YuNet;
  folder model di OpenCV Zoo adalah MIT — verifikasi file LICENSE di folder
  model saat mengambil, dan simpan salinannya di repo.
- Runtime **tract** (Sonos) **MIT/Apache-2.0** (dual, pilih salah satu; file
  protos TensorFlow/ONNX dikecualikan dari pernyataan itu), pure Rust, load ONNX,
  jalan di Windows/Linux/macOS/embedded. Bukti: https://github.com/sonos/tract
- Belum terverifikasi: apakah tract menjalankan graf YuNet persis (opset/operator)
  tanpa modifikasi di Windows x64 — ini butuh spike teknis, bukan asumsi.
  Bobot binary tract juga belum diukur untuk laptop kentang.

**MediaPipe (Google) / BlazeFace**
- Framework **Apache-2.0**; model BlazeFace short-range ±229.746 byte,
  full-range ±1,1 MB, model card menyatakan **Apache License 2.0**.
  Bukti: https://huggingface.co/litert-community/MediaPipe-FaceDetector-BlazeFace-Short-Range ,
  https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Full%20Range).pdf ,
  https://developers.google.com/edge/mediapipe/solutions/agents
- Kelemahan untuk AdiStudio Rust/Windows: runtime-nya TFLite/LiteRT (C++),
  bukan pure Rust; membundelnya berarti DLL native besar + binding, paling berat
  di antara tiga kandidat untuk target ringan. (Angka ukuran DLL tidak
  diverifikasi di sini; kesimpulan "paling berat" berdasarkan arsitektur
  runtime, bukan pengukuran.)

### Kesimpulan item 5: BISA DITUTUP LAWFUL — rekomendasi berurutan

1. **Paling ringan lawful dibundel: rustface BSD-2-Clause + model SeetaFace**
   (pure Rust, satu model, tanpa runtime ML). Cocok bila kebutuhan hanya
   "ada wajah di mana" untuk auto-frame kasar. Sertakan teks BSD-2 + copyright.
2. **Paling seimbang kualitas/lisensi: YuNet MIT (±233 KB) + tract MIT/Apache**,
   bila spike membuktikan tract menjalankan YuNet di Windows dan bobot binary
   masih masuk akal. Dapat 5 landmark untuk framing lebih stabil.
3. **MediaPipe Apache-2.0 lawful tapi tidak direkomendasikan** untuk AdiStudio:
   lisensi bersih, runtime paling berat dan bukan Rust-native.
- Ketiganya lawful dibundel ke AdiStudio GPL-3.0-only maupun MIT/Apache
  (BSD-2/MIT/Apache semua permisif), dengan kewajiban notice masing-masing.
  Hindari model InsightFace dsb. yang bobotnya non-komersial — tidak dipakai
  di sini, dicatat agar tidak salah ambil nanti.

---

## 6. Windows SAPI TTS dari Rust / PowerShell

### Bukti

- `System.Speech.Synthesis.SpeechSynthesizer` (.NET, di atas SAPI) menyediakan
  `Speak`/`SpeakAsync`, `SelectVoice`, `Rate`, `Volume`, dan
  `SetOutputToWaveFile`/`SetOutputToWaveStream` untuk menulis WAV.
  Bukti: https://learn.microsoft.com/hi-in/dotnet/api/system.speech.synthesis.speechsynthesizer?view=net-9.0
- Dari PowerShell (bawaan Windows, tanpa install apa pun):
  `Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak('...')`
  dan `GetInstalledVoices()` untuk daftar voice; voice yang tersedia tergantung
  yang terinstal di Windows user (mis. David/Zira en-US; bahasa Indonesia hanya
  bila voice-nya terinstal). Bukti: https://skillmd.com/skills/dvcrn/win-tts ,
  https://clawhub.ai/Korddie/skills/sapi-tts
- Dari Rust ada dua jalur: (a) spawn PowerShell dengan teks lewat stdin/file
  (hindari interpolasi string ke command line — risiko quoting/injeksi dari
  teks chat), atau (b) COM langsung ke SAPI5 `ISpVoice` lewat crate `windows`
  (binding Microsoft; lisensi crate MIT/Apache — **belum diverifikasi di riset
  ini**, cek sebelum pakai) / crate pembungkus seperti win-wrap (lisensi juga
  belum diverifikasi). Bukti keberadaan pembungkus Rust:
  https://docs.rs/win-wrap/latest/win_wrap/tts/struct.Sapi5TtsSynthesizer.html

### Kesimpulan item 6: BISA DITUTUP LAWFUL, paling ringan

- SAPI adalah komponen OS Windows; tidak ada yang perlu dibundel/dilisensikan
  ulang. Jalur PowerShell-subprocess adalah yang paling sedikit dependensi dan
  cukup untuk TTS chat/gift; tulis WAV via `SetOutputToWaveFile` lalu campur ke
  mixer AdiStudio (lebih terkontrol daripada bunyi langsung ke speaker).
- Beda yang tersisa bersifat kualitas, bukan hukum: voice SAPI klasik terdengar
  robotik dan pilihan bahasa tergantung instalasi user; voice natural Windows 11
  tidak semuanya terekspos ke SAPI5 klasik. Jangan menjanjikan voice Indonesia
  bila belum terinstal di laptop user.

---

## Ringkasan keputusan per item

| # | Item | Kesimpulan | Alasan inti |
|---|------|-----------|-------------|
| 1 | ReaStream receiver native | **Beda permanen** (host VST user-install = parsial) | Protokol proprietary Cockos, packet format/port tidak terdokumentasi publik, tidak ada receiver OSS berlisensi jelas, binary tidak boleh dibundel tanpa lisensi redistribusi |
| 2a | scrcpy camera+audio+WiFi | **Bisa lawful** | Apache-2.0, subprocess terpisah; syarat Android 12+/11+, USB/wireless debugging, adb; Windows tanpa V4L2 sink |
| 2b | AirPlay (UxPlay/RPiPlay) | **Bisa lawful bersyarat, tidak bersih** | GPLv3: aggregate terpisah OK + kewajiban source; link ke MIT/Apache tidak OK; risiko FairPlay/IP Apple diakui proyeknya sendiri |
| 3 | Multi-guest/co-host host actions | **Beda permanen** (read-only event bisa) | Hanya checkpoint + event masuk yang terdokumentasi; tidak ada endpoint invite/permit/RTC host terverifikasi; layanan pihak ketiga melanggar batasan session |
| 4a | Boost/Promote purchase | **Bisa lawful via web resmi**; native = beda | Permukaan resmi tiktok.com/promote ada; eligibility 18+/1.000 followers tetap di TikTok; tidak ada endpoint purchase unofficial terverifikasi |
| 4b | Viewer Wishes gift bar resmi | **Sebagian** (overlay lokal bisa; resmi beda permanen) | Fitur resmi ada, endpoint start/sync tidak terdokumentasi publik; poin bisa dihitung lokal dari event gift |
| 4c | Signing X-Bogus/X-Gnarly | **Read-path bisa tanpa signer** | PirateTok live-rs 0BSD terverifikasi tanpa signer untuk event; signer MIT (justscrapeme) hanya cadangan berisiko ToS; spleenish tanpa lisensi = jangan salin; sign-server pihak ketiga ditolak |
| 4d | Metadata mid-live update | **Beda permanen** | Hanya room/create + room/info yang terdokumentasi; tidak ada endpoint update tengah LIVE |
| 5 | Face detection | **Bisa lawful** | rustface BSD-2 paling ringan; YuNet MIT + tract MIT/Apache paling seimbang (perlu spike); MediaPipe Apache lawful tapi runtime terberat |
| 6 | SAPI TTS | **Bisa lawful** | Komponen OS, PowerShell/System.Speech tanpa bundel; kualitas voice tergantung instalasi user |

## Yang sengaja TIDAK diklaim (tanpa bukti cukup)

- Nomor port dan format paket ReaStream.
- Lisensi FFmpeg/SDL persis di zip rilis scrcpy Windows; lisensi crate `windows`
  dan win-wrap; lisensi haig233/tiktok-xgnarly-decoded.
- Bahwa tract menjalankan YuNet tanpa modifikasi; bobot binary tract/UxPlay+
  GStreamer di laptop kentang; akurasi rustface vs YuNet pada kamera user.
- Bahwa endpoint unofficial mana pun aman dari pembatasan akun TikTok —
  unofficial yang bukan ilegal tetap bisa melanggar ToS platform.
- Ukuran model rustface dan kualitas voice SAPI bahasa Indonesia di laptop user.

## Sumber utama (URL persis seperti ditemukan)

- Cockos ReaPlugs: https://www.reaper.fm/reaplugs/
- scrcpy: https://github.com/genymobile/scrcpy
- UxPlay README (mirror): https://raw.githubusercontent.com/feiser2016/UxPlay/master/README.md
- RPiPlay README (mirror): https://raw.githubusercontent.com/alexeyavb/RPiPlay/master/README.md
- PirateTok endpoints: https://piratetok.rosint.org/wiki/indexes/endpoints.html
- PirateTok live-rs: https://docs.rs/crate/piratetok-live-rs/latest
- Link-mic events: https://ttl.docs.isaackogan.com/events/battles-and-cohosting/
- Viewer Wishes resmi: https://www.tiktok.com/live/studio/help/article/Boost-viewer-engagement/Viewer-Wishes-Let-viewers-support-the-content-they-want-to-see?lang=en
- rustface: https://github.com/atomashpolskiy/rustface
- tract: https://github.com/sonos/tract
- YuNet files/lisensi: https://tech.swallow-incubate.com/en/liveness/yunet-sface-model-files/
- MediaPipe BlazeFace: https://huggingface.co/litert-community/MediaPipe-FaceDetector-BlazeFace-Short-Range
- Microsoft SpeechSynthesizer: https://learn.microsoft.com/hi-in/dotnet/api/system.speech.synthesis.speechsynthesizer?view=net-9.0
- Upstream GPL-3.0-only: https://github.com/hayzeedsukacuking/tiktok-studio-lite/commit/fa6c96d0f8d17d0f64f4e64f5b989a23b2a63b97
- Issue lisensi referensi: https://github.com/wans-studio/tiktok-studio-rust---by-jiwandev/issues/4
