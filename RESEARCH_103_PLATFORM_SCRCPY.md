# AdiStudio — Research 1.0.3: Platform + scrcpy bundel lawful

Tanggal riset: 25 Desember 2026 (WIB). Riset saja; tidak ada kode AdiStudio diubah.
Acuan: `RESEARCH_102.md` + `REFERENCE_INVENTORY.md` (item 37/56/60/66/83/84).
Batasan Ximena: unofficial boleh asal bukan ilegal; akun sendiri; tanpa bypass
eligibility/paywall; session tidak ke pihak ketiga (termasuk sign-server);
GPL/AGPL tidak disalin/dibundel ke AdiStudio MIT/Apache.
Metode bagian A: unduh zip rilis resmi ke scratch, verifikasi SHA256 terhadap
`SHA256SUMS.txt` resmi, inspeksi isi/`strings`/PE, tes launch di Wine server.
Metode bagian B: web search + GitHub code search + baca file LICENSE repo
langsung via GitHub connector, 25 Des 2026.

---

## A) scrcpy bundel lawful

### A.1 Rilis Windows resmi terbaru

- **scrcpy v5.2** (22 Desember 2026) adalah rilis terbaru saat riset ini —
  lebih baru dari v5.1 yang disebut referensi [W]/RESEARCH_102.
  Bukti: https://github.com/Genymobile/scrcpy/releases
- Aset Windows: `scrcpy-win64-v5.2.zip`, `scrcpy-win32-v5.2.zip`,
  `scrcpy-winarm64-v5.2.zip`, plus `SHA256SUMS.txt` (+ tanda tangan GPG).
  Untuk laptop kentang x64 AdiStudio cukup **win64**; win32/winarm64 tidak perlu
  dibundel (hemat ukuran), kecuali mau cakupan ARM.
- Dependensi terbundel v5.2 (dari catatan rilis v5.1 + verifikasi binary di
  bawah): platform-tools/adb **37.0.4**, FFmpeg **9.1**, SDL **3.4.22**,
  dav1d 1.5.5, libusb 1.0.30.
- Peringatan resmi: hanya unduh dari repo Genymobile; situs "scrcpy" lain
  bukan resmi. Bundel AdiStudio harus mengambil dari rilis resmi dan mem-pin
  versi + SHA256, bukan dari mirror.

### A.2 Isi zip win64 v5.2 (terverifikasi langsung)

Zip: **11.573.683 byte (±11,0 MiB)**; SHA256
`f5f70ed1f7fa09577f1b6d79743623bfd52f325c5e4d3c37eec6771d8234e0fa` —
**cocok persis** dengan `SHA256SUMS.txt` resmi rilis v5.2.
Isi ter-ekstrak **27.130.459 byte (±25,9 MiB)**, 16 file:

| File | Ukuran (byte) | Keterangan |
|---|---:|---|
| `scrcpy.exe` | 815.877 | client x86-64 |
| `scrcpy-server` | 734.678 | server Android (di-push via adb) |
| `adb.exe` | 8.680.600 | **PE32 32-bit** (bawaan Google platform-tools, jalan via WOW64 di Windows 64-bit) |
| `AdbWinApi.dll` / `AdbWinUsbApi.dll` | 108.184 / 73.368 | 32-bit, pasangan adb |
| `avcodec-63.dll` | 8.735.232 | FFmpeg 9.1 (dav1d ter-link statis di dalamnya) |
| `avformat-63.dll` | 762.880 | FFmpeg |
| `avutil-61.dll` | 1.071.104 | FFmpeg |
| `swresample-7.dll` | 144.384 | FFmpeg |
| `SDL3.dll` | 5.747.590 | SDL 3.4.22 |
| `libusb-1.0.dll` | 233.725 | libusb 1.0.30 |
| `LICENSE.txt` | 11.387 | teks Apache-2.0 scrcpy saja |
| `scrcpy.png`, `disconnected.png`, `open_a_terminal_here.bat`, `scrcpy-noconsole.vbs` | kecil | aset/launcher |

**Temuan penting:** zip resmi hanya menyertakan `LICENSE.txt` Apache-2.0 milik
scrcpy. **Tidak ada** NOTICE adb, teks LGPL FFmpeg/libusb, lisensi SDL/dav1d di
dalam zip. Jadi "bundel zip apa adanya" belum memenuhi kewajiban notice
komponen lain — AdiStudio wajib menambahkan paket notice sendiri (A.4).
Ini kekurangan dokumentasi rilis upstream, bukan larangan redistribusi.

Dampak ukuran installer: +±11 MiB terkompresi / +±26 MiB terpasang. Itu jauh
lebih besar dari installer AdiStudio sekarang (±4,7 MB menurut inventory
item 86) — keputusan bundel vs unduh-saat-dibutuhkan (Extension Hub) adalah
tradeoff ukuran, bukan hukum. Secara hukum keduanya sama-sama redistribusi
saat binary sampai ke user.

### A.3 Lisensi persis per komponen (FFmpeg: LGPL, bukan GPL)

| Komponen | Versi | Lisensi persis | Bukti |
|---|---|---|---|
| scrcpy (client+server) | 5.2 | **Apache-2.0** (Copyright Genymobile 2018; Romain Vimont 2018–2026). Repo tidak punya file NOTICE terpisah; `LICENSE.txt` di zip adalah teks Apache-2.0. | https://github.com/Genymobile/scrcpy ; `LICENSE.txt` di zip |
| adb + AdbWinApi/AdbWinUsbApi (platform-tools) | 37.0.4 | **Apache-2.0** (AOSP) dengan komponen MIT/BSD di dalamnya; `NOTICE.txt` platform-tools wajib disertakan. | https://deepwiki.com/mitmproxy/android-unpinner/8.2-licensing ; teks NOTICE platform-tools (Apache-2.0 + BSD/MIT) |
| FFmpeg `avcodec/avformat/avutil/swresample` | 9.1 (libavcodec 63.24.100) | **LGPL-2.1-or-later — BUKAN GPL, BUKAN nonfree.** String di binary sendiri: `libavcodec license: LGPL version 2.1 or later` (sama untuk avformat/avutil/swresample). Configure line tertanam di `avutil-61.dll` **tidak** mengandung `--enable-gpl`, `--enable-nonfree`, `--enable-version3`, dan tidak ada libx264/x265; decoder native saja (h264/hevc/av1/vp8/vp9/opus/aac/flac/png) + libdav1d + zlib, `--enable-shared --disable-static`. | inspeksi binary zip resmi (A.2); aturan umumnya https://ffmpeg.org/legal.html |
| dav1d (statis di dalam avcodec) | 1.5.5 | **BSD-2-Clause** | https://android.googlesource.com/platform/external/libdav1d/+/52e9b43 |
| SDL3 | 3.4.22 | **zlib license** (Copyright Sam Lantinga) | https://github.com/libsdl-org/SDL ; https://wiki.libsdl.org/SDL3/FrontPage |
| libusb | 1.0.30 | **LGPL-2.1-or-later** | https://github.com/PXLogic/libusb (mirror; teks COPYING libusb LGPL-2.1+) |
| zlib (di dalam FFmpeg) | — | zlib license | configure `--enable-zlib` di binary |

Kesimpulan lisensi: **tidak ada komponen GPL/AGPL di zip resmi v5.2.**
Yang ada: Apache-2.0 (scrcpy, adb), LGPL-2.1+ (FFmpeg, libusb — sebagai DLL
terpisah/dynamic linking), zlib (SDL, zlib), BSD-2 (dav1d). Semua kompatibel
dibundel sebagai **proses/DLL terpisah** di samping AdiStudio MIT/Apache:
LGPL tidak mengontaminasi AdiStudio selama (1) FFmpeg/libusb tetap DLL
terpisah yang bisa diganti user (relink), (2) tidak di-link statis ke binary
AdiStudio, (3) kewajiban source/notice LGPL dipenuhi (A.4). Ini menutup
keraguan RESEARCH_102 §2a soal "FFmpeg build LGPL/GPL?" — jawabannya LGPL,
terbukti dari binary rilis itu sendiri, bukan asumsi.

Catatan paten (bukan lisensi copyright): decoder H.264/H.265/AV1 membawa
risiko paten codec yang sama seperti FFmpeg di mana-mana; build ini hanya
decoder (bukan encoder x264), dan scrcpy mendistribusikannya secara publik.
Dicatat sebagai risiko umum, bukan penghalang bundel.

### A.4 NOTICE/paket lisensi yang wajib disertakan AdiStudio

Di folder bundel (mis. `scrcpy/` di samping `scrcpy.exe`) + halaman
Third-party licenses di app, sertakan:

1. `LICENSE.txt` Apache-2.0 scrcpy (sudah di zip, jangan dibuang) + atribusi
   "scrcpy © Genymobile / Romain Vimont, Apache-2.0" + URL repo + versi pin.
2. **`NOTICE.txt` platform-tools** persis dari paket platform-tools 37.0.4
   resmi Google (Apache-2.0 + pemberitahuan MIT/BSD komponen adb) — file ini
   **tidak ada di zip scrcpy**, harus diambil dari distribusi platform-tools
   dan disimpan di repo AdiStudio agar tidak hilang saat update pin.
3. Teks **LGPL-2.1** lengkap + pernyataan: "This software uses libraries from
   the FFmpeg project under the LGPLv2.1" dan libusb LGPL-2.1+, beserta
   **corresponding source**: tautan/arsip source FFmpeg 9.1 + libusb 1.0.30
   persis versi terbundel, configure line FFmpeg (tertanam di binary, salin ke
   file notice), dan skrip build deps scrcpy (`app/deps`) sebagai cara
   reproduksi. Checklist resmi FFmpeg meminta source di-host di server yang
   sama dengan binary — praktik amannya: lampirkan arsip source LGPL di
   halaman rilis AdiStudio yang sama, jangan hanya menautkan ke ffmpeg.org.
   Bukti checklist: https://ffmpeg.org/legal.html
4. Teks lisensi **zlib** SDL (Copyright Sam Lantinga) + atribusi SDL3 3.4.22.
5. Teks **BSD-2-Clause dav1d** + copyright VideoLAN/dav1d contributors
   (karena ter-link statis ke avcodec, notice-nya tetap wajib).
6. Pernyataan tidak ada afiliasi/endorsement Genymobile/Google/TikTok;
   jangan memakai nama/logo scrcpy seolah produk AdiStudio (trademark).
7. SHA256 zip resmi + versi pin dicatat di THIRD_PARTY_NOTICES AdiStudio;
   update pin = ulangi verifikasi configure line (build masa depan bisa saja
   berubah lisensi bila upstream mengaktifkan komponen GPL — jangan auto-update
   bundel tanpa cek ulang A.3).

### A.5 Bersih untuk installer AdiStudio?

**Ya, bersih — dengan syarat paket notice A.4 ditambahkan.** Bundel binary
resmi utuh sebagai subprocess terpisah (AdiStudio me-launch `scrcpy.exe`
dengan argumen CLI, membaca stdout/stderr/exit code) adalah jalur paling
bersih: tidak menyalin kode scrcpy/FFmpeg ke AdiStudio, tidak link statis,
DLL LGPL bisa diganti user, dan tidak ada GPL/AGPL yang ikut. Yang **tidak**
bersih: (a) membundel zip apa adanya tanpa notice adb/FFmpeg/SDL/dav1d,
(b) mengambil binary dari situs mirror "scrcpy" tidak resmi,
(c) memodifikasi `scrcpy.exe`/DLL lalu tetap mengklaimnya rilis resmi
(modifikasi memicu kewajiban source LGPL untuk bagian yang diubah dan
notice perubahan Apache-2.0).

Syarat user yang tetap ada (dari RESEARCH_102, tidak berubah): Android 12+
kamera, 11+ audio, USB debugging / wireless pairing, Windows tanpa V4L2
sink sehingga frame masuk via window capture atau jalur lain yang AdiStudio
pilih. Itu beda UX, bukan beda hukum.

### A.6 Tes launch/error path di Wine/server (dilakukan 25 Des 2026)

Lingkungan: Wine 9.0 server, prefix win64 di disk (prefix di tmpfs 512 MiB
penuh → gagal; pakai prefix di home/workspace). Hasil nyata:

| Tes | Hasil |
|---|---|
| `wine scrcpy.exe --version` | ✅ exit 0: `scrcpy 5.2`, SDL 3.4.22/3.4.22, libavcodec 63.24.100, libavformat 63.16.100, libavutil 61.19.100, libusb 1.0.30 — semua DLL termuat |
| `wine scrcpy.exe --help` | ✅ usage tampil |
| `wine scrcpy.exe --tidak-ada` | ✅ error `unknown option` (exit non-nol) |
| `wine scrcpy.exe` tanpa device | ⚠️ exit 1 dengan `ERROR: Could not start adb server` / `Server connection failed` — karena `adb.exe` **32-bit** gagal di-spawn Wine server ini (`CreateProcessW() error 1359`, `syswow64\ntdll.dll c0000135`; Wine build ini tanpa WOW64 32-bit yang bekerja, `WINEARCH=win32` ditolak "not supported in wow64 mode") |
| `wine adb.exe version/devices` | ❌ gagal muat yang sama (32-bit) |
| SDL3.dll dihapus lalu launch | exit 53 tanpa output — AdiStudio harus mendeteksi exit≠0 + stderr kosong sebagai "bundel rusak/DLL hilang", bukan diam |
| `scrcpy.exe --list-cameras` tanpa device | exit 1, error adb yang sama |

Interpretasi jujur: kegagalan adb adalah **batas Wine server ini**, bukan
bukti gagal di Windows asli (Windows 64-bit menjalankan adb 32-bit via WOW64;
itulah cara zip resmi dipakai jutaan user). Yang bisa dibuktikan di server:
binary utuh, DLL termuat, versi cocok, error path menghasilkan exit code +
pesan yang bisa ditangkap AdiStudio. Yang **hanya** bisa dibuktikan di
laptop Ximena: adb start-server, pairing USB/WiFi, kamera/mic HP nyata,
window capture, latency. Rekomendasi wiring: AdiStudio menangkap
stdout/stderr + exit code, memetakan `Could not start adb server` /
`no devices` / exit 53 ke pesan Indonesia yang jelas, dan menyediakan tombol
"tes scrcpy" yang menjalankan `--version` sebagai health check bundel.

---

## B) Riset ulang bahan GitHub terbaru (sejak RESEARCH_102)

### B.1 Boost purchase desktop — tetap tidak ada jalur native lawful baru

- Tidak ditemukan repo/endpoint purchase Promote/Boost LIVE desktop yang
  terdokumentasi publik dan lawful. Pencarian GitHub code
  `promote webcast order tiktok live` tidak menghasilkan kontrak purchase;
  PirateTok endpoint reference tetap tidak mencantumkan promote/boost
  purchase. Bukti: https://piratetok.rosint.org/wiki/indexes/endpoints.html
- Yang "baru" di permukaan resmi adalah TikTok Marketing API (Ads/Spark Ads),
  tapi itu **bukan** Boost/Promote LIVE: butuh akun advertiser/perusahaan,
  app review, dan menjual campaign iklan, bukan tombol Boost LIVE kreator.
  Memakainya untuk meniru Boost = produk berbeda + eligibility berbeda.
  Bukti: https://precisian.io/blog/en/posts/tiktok-ads-api/ ;
  http://bundle.social/blog/tiktok-ads-api
- Repo spam "boost reach 2026" yang muncul di pencarian (mis.
  LegendMake81/TikTok-Reach-Pro-2026) tidak punya lisensi jelas/kontrak
  purchase dan tidak layak jadi bahan. Bukti keberadaan:
  https://github.com/LegendMake81/TikTok-Reach-Pro-2026-Intelligent-Video-Promotion-Audience-Growth-System
- **Kesimpulan tetap:** bisa ditutup lawful hanya via handoff permukaan web
  resmi Promote TikTok (eligibility 18+/1.000 followers + pembayaran tetap
  di TikTok); pembelian native in-app AdiStudio **tetap beda**.

### B.2 Viewer Wishes gift bar resmi — start/sync tetap tidak ada; event masuk terkonfirmasi

- Tidak ditemukan endpoint create/start/stop Viewer Wishes yang
  terdokumentasi publik. Pencarian `viewer_wishes tiktok` /
  `viewer_picks webcast create` hanya menemukan: flag room
  `has_viewer_wishes_game_tricks` di fixture, dan **dekompilasi app TikTok**
  (`akitaonrails/tiktok_analysis`, kode proprietary hasil decompile —
  **bukan bahan lawful, jangan disalin/dijadikan acuan implementasi**).
- Kemajuan kecil yang lawful: event masuk resmi **`WebcastViewerPicksUpdateMessage`**
  (update_type + ViewerPicksInfo) terdekode di keluarga PirateTok
  (0BSD) dan disebut sebagai `viewerPicksUpdate` di dokumentasi event.
  Artinya bila Viewer Wishes dimulai dari permukaan resmi (LIVE Studio/app),
  AdiStudio bisa **menampilkan state gift bar resmi secara read-only/sinkron**
  dari event — lebih baik dari hitung lokal murni, tapi tetap bukan
  mengaktifkan/mengendalikan gift bar resmi dari AdiStudio.
  Bukti: https://hex.pm/packages/piratetok_live/0.1.5/files/lib/piratetok/events/mapper.ex ;
  repo PirateTok/live-rs lisensi 0BSD terverifikasi dari file LICENSE
  (Copyright Zmole Cristian) https://github.com/PirateTok/live-rs
- **Kesimpulan tetap sebagian:** overlay lokal + sinkronisasi read-only dari
  event ViewerPicks bisa; start/stop gift bar resmi dari AdiStudio **tetap beda**.

### B.3 Request signing lokal bersih — ada bahan MIT terverifikasi, tetap cadangan berisiko

Perubahan sejak RESEARCH_102: lisensi dua repo signer kini terverifikasi
langsung dari file LICENSE, dan ada satu repo overlay MIT baru. **Tidak ada
rekomendasi mengirim session ke signer pihak ketiga** (EulerStream/TikTool/
SignTok hosted dsb. tetap ditolak batasan session).

| Repo | Lisensi (terverifikasi) | Isi / status | Penilaian |
|---|---|---|---|
| haig233/tiktok-xgnarly-decoded | **MIT** (file LICENSE dibaca langsung; di RESEARCH_102 belum terverifikasi) | Encoder/decoder X-Gnarly murni JS, webmssdk 5.1.3-ZTCA, label "educational/research only", hanya X-Gnarly | Boleh dipelajari/diadaptasi dengan notice MIT; versi SDK cepat basi; label edukasi bukan larangan lisensi, tapi sinyal risiko ToS |
| justscrapeme/tiktok-web-reverse-engineering | **MIT** (Copyright 2025 Just Scrape, file LICENSE dibaca langsung) | X-Gnarly/X-Bogus web | Sama seperti di atas |
| n1tr00-10/tiktok-web-signature | MIT menurut ulasan sekunder, **repo 404 saat dicek 25 Des 2026** | X-Gnarly/X-Dynosaur Python SDK 5.3.2, X-Bogus hanya placeholder | **Jangan jadikan fondasi** — repo hilang/berpindah, tidak bisa di-pin/diverifikasi |
| spleenish/tiktok-api | **Tanpa lisensi** (tetap) | X-Bogus/X-Gnarly/X-Argus Python, update Mar 2026 | Jangan salin kode; fakta algoritma saja |
| talkaboutdesign/tiklive (baru, 21 Des 2026) | **MIT** (Copyright 2026 Talkabout Design LLC, file LICENSE dibaca langsung) | Server event LIVE + overlay lokal (chat/alert/goal bar), protokol web privat, read-path | Bahan overlay lokal lawful tambahan; bukan signer, bukan write-path |
| PirateTok/live-rs | **0BSD** (file LICENSE dibaca langsung) | Read-path event tanpa signer/API key | Tetap fondasi read-path terbersih |

Bukti URL: https://@github.com/haig233/tiktok-xgnarly-decoded ;
https://github.com/spleenish/tiktok-api ; https://github.com/talkaboutdesign/tiklive ;
https://docs.rs/crate/piratetok-live-rs/latest ;
https://hysenlabs.com/projects/n1tr00-10-tiktok-web-signature (ulasan sekunder
n1tr00, repo-nya sendiri 404).

- **Kesimpulan:** read-path **bisa ditutup lawful tanpa signer** (PirateTok
  0BSD). Signing lokal bersih secara lisensi **ada** (MIT haig233/justscrapeme,
  dihitung lokal, session tidak keluar), tapi meniru anti-bot TikTok = risiko
  ToS/pembatasan akun + target bergerak (5.1.3 vs 5.3.x). Statusnya tetap
  **cadangan terakhir untuk write-path akun sendiri**, bukan fondasi, dan
  tidak membuka endpoint yang memang tidak terdokumentasi (B.1/B.2/B.4/B.5).

### B.4 Multi-guest invite — tetap tidak ada jalur lawful baru

- PirateTok endpoint reference tetap hanya: `GET /webcast/cohost/cohost_checkpoint/`
  dan `GET /webcast/linkmic_multi_guest/webapp/audience_room_enter_backup/`
  (probe, interpretasi belum pasti). Tidak ada invite/apply/permit/kick/RTC
  host desktop terverifikasi. Bukti:
  https://piratetok.rosint.org/wiki/indexes/endpoints.html ;
  https://piratetok.rosint.org/wiki/protocol/rooms.html
- Satu-satunya "endpoint invite" yang muncul di GitHub code search berasal
  dari **dekompilasi app Android TikTok** (`akitaonrails/tiktok_analysis`) —
  kode proprietary, bukan open source berlisensi; memakai/menyalinnya bukan
  jalur lawful bersih dan tidak direkomendasikan. Keberadaannya hanya
  membuktikan fitur itu mobile-native, bukan kontrak desktop.
- Layanan pihak ketiga cohost (TikUltra MCP `POST /v1/account/live/cohost`)
  tetap ada dan tetap **ditolak**: session akun melewati pihak ketiga.
  Bukti: https://glama.ai/mcp/connectors/com.tikultra.mcp/tik-ultra-tik-tok-and-tik-tok-shop-public-data-mcp/tools/tikultra_account_live_cohost
- **Kesimpulan tetap beda:** state co-host read-only dari event masuk bisa;
  aksi host multi-guest (invite/terima/kick/layout/RTC) dari AdiStudio
  **tetap beda** sampai ada kontrak publik lawful baru.

### B.5 Metadata mid-live — tetap tidak ada endpoint update

- Pencarian `webcast/room/modify tiktok` di GitHub code: **0 hasil**.
  PirateTok tetap hanya `room/create` (metadata sebelum LIVE), `room/info`
  (baca), `finish_abnormal`. Tidak ada update judul/topik/cover tengah LIVE
  yang terdokumentasi publik. Bukti:
  https://piratetok.rosint.org/wiki/indexes/endpoints.html
- **Kesimpulan tetap beda:** metadata diatur sebelum LIVE; saat live tampilkan
  read-only dan arahkan perubahan ke permukaan resmi TikTok.

---

## Ringkasan final per item: bisa ditutup / tetap beda + bukti

| Item | Status | Bukti inti |
|---|---|---|
| scrcpy bundel binary resmi v5.2 + notices | **Bisa ditutup lawful** | Zip resmi 11,0 MiB, SHA256 cocok `SHA256SUMS.txt`; FFmpeg terbukti **LGPL-2.1+** dari string+configure binary (tanpa `--enable-gpl/nonfree`), SDL zlib, dav1d BSD-2, libusb LGPL-2.1+, scrcpy/adb Apache-2.0; tidak ada GPL/AGPL; syarat: tambah NOTICE adb + teks LGPL/zlib/BSD + corresponding source LGPL (A.4), subprocess terpisah, DLL tidak di-link statis |
| scrcpy launch/error path di server | **Bisa dites sebagian** | Wine: `--version/--help` exit 0, opsi salah & tanpa device exit 1 berpesan; adb 32-bit gagal spawn di Wine server (batas WOW64 Wine, bukan Windows); kamera/pairing nyata hanya laptop |
| Boost purchase desktop native | **Tetap beda** (handoff web resmi bisa) | Tidak ada endpoint purchase publik; Marketing API = Ads perusahaan, bukan Promote LIVE; eligibility/pembayaran tetap di TikTok |
| Viewer Wishes gift bar resmi (start/stop) | **Tetap beda** (overlay lokal + sinkron event bisa) | Tidak ada endpoint start/sync publik; `WebcastViewerPicksUpdateMessage` di PirateTok 0BSD memberi state read-only bila dimulai dari permukaan resmi |
| Request signing lokal | **Read-path bisa tanpa signer; signer MIT = cadangan berisiko** | PirateTok live-rs 0BSD terverifikasi; haig233 + justscrapeme MIT terverifikasi dari LICENSE; n1tr00 repo 404; spleenish tanpa lisensi; sign-server pihak ketiga ditolak |
| Multi-guest invite host desktop | **Tetap beda** | Hanya checkpoint + probe + event masuk; satu-satunya invite dari dekompilasi proprietary (ditolak); layanan pihak ketiga melanggar batasan session |
| Metadata mid-live update | **Tetap beda** | `webcast/room/modify` 0 hasil GitHub; hanya create sebelum LIVE + info read-only |

Tidak diklaim: keamanan ToS endpoint unofficial mana pun; keberhasilan adb/
kamera scrcpy di laptop sebelum dites di laptop; lisensi build scrcpy masa
depan (wajib cek ulang tiap pin); bahwa event ViewerPicks selalu terkirim
untuk semua region/akun (perlu bukti LIVE nyata akun Ximena).
