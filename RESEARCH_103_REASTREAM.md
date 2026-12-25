# RESEARCH 103 — ReaStream: host VST resmi instalasi user (riset saja, 2026-12-25)

Konteks: AdiStudio Rust native Windows (MIT / MIT OR Apache-2.0), referensi
punya "ReaStream DAW Receiver UDP 58775". Lanjutan `RESEARCH_102.md` §1.
Aturan main dari user: unofficial boleh asal bukan ilegal, lisensi dicek,
kode GPL tidak disalin. Dokumen ini riset saja; tidak ada kode diubah.
Ini bukan nasihat hukum.

## Kesimpulan dulu

1. **ReaStream resmi = VST2 saja, bukan VST3.** ReaPlugs v2.36 (2 Jan 2016)
   adalah "ReaPlugs VST FX Suite" 32/64-bit Windows; tidak ada build VST3
   dari Cockos yang ditemukan. Konsekuensi: host VST3 (yang lisensinya
   sekarang bersih MIT) **tidak** menyelesaikan ReaStream. Yang dibutuhkan
   adalah host **VST2** yang memuat `reastream-standalone.dll` 64-bit
   instalasi user sendiri.
2. **Jalur implementasi konkret yang direkomendasikan:** helper process
   terpisah milik AdiStudio sendiri (`AdiStudio-VstHost.exe`, atau binary
   yang sama di-re-exec dengan flag helper) yang memuat DLL user, membuka
   editor plug-in di jendela floating milik helper, menjalankan
   `processReplacing` dengan input silence, dan mengirim output planar
   f32 ke mixer AdiStudio lewat shared-memory ring / pipe. AdiStudio tidak
   membundel binary Cockos; user install ReaPlugs sendiri dari Cockos.
   Spike dulu crate `vst-audio` (MIT OR Apache-2.0, worker terpisah) —
   kalau packaging worker + editor + state-nya terbukti jalan dengan
   ReaStream, itu menghemat menulis host sendiri; fallback-nya host VST2
   minimal tulisan sendiri di dalam helper (definisi ABI fungsional
   ditulis sendiri, tanpa header SDK Steinberg, tanpa menyalin VeSTige/
   OBS yang GPL).
3. **Lisensi VST2 adalah titik abu-abu yang tidak bisa dihilangkan:**
   Steinberg berhenti menerbitkan lisensi VST2 sejak Oktober 2018 dan
   menyatakan produk baru pendukung VST2 tidak diizinkan di bawah rezim
   lisensinya. Host clean-room tanpa SDK adalah praktik interoperabilitas
   yang dipakai banyak proyek, tapi **tidak bisa diklaim "berlisensi
   Steinberg"** dan risiko keberatan Steinberg tidak nol. Kalau syaratnya
   nol risiko hukum sama sekali, ReaStream resmi tidak bisa ditutup —
   hanya host VST3 untuk plug-in lain yang bersih penuh.
4. **Format paket kompatibel:** riset publik terbaru (Des 2026) tetap tidak
   menemukan spec/receiver ReaStream open source, dan pencarian persis
   `"58775" ReaStream` tidak menghasilkan satu pun hasil relevan. Port
   58775 hanya berasal dari referensi, bukan bukti publik. Receiver UDP
   "ReaStream-style" yang sudah ada di AdiStudio tidak terbukti kompatibel
   dengan plug-in Cockos asli dan harus tetap dilabeli jujur begitu.

## 1. Fakta dasar ReaStream / ReaPlugs

- Cockos: ReaPlugs gratis, "freely usable", "portable (copy installed
  files and run)", tanpa copy protection, support Windows + WINE, unduhan
  v2.36 32-bit dan 64-bit (2 Jan 2016), copyright Cockos 2006–2016.
  ReaStream: streaming audio/MIDI host-ke-host lewat segmen LAN, beda host
  software di tiap ujung, UDP broadcast one-to-many.
  Bukti: https://www.reaper.fm/reaplugs/
- Tidak ada teks lisensi redistribusi: membundel `reastream-standalone.dll`
  ke installer AdiStudio tetap **tanpa dasar lisensi tertulis** (sama
  seperti kesimpulan RESEARCH_102). Yang lawful: user mengunduh/install
  sendiri dari Cockos, AdiStudio hanya memuat file yang sudah ada di
  mesin user — pola yang sama dengan OBS/DAW.
- Formatnya VST2.x: semua panduan OBS memakai filter "VST 2.x Plug-in"
  dan memilih `reastream-standalone`; OBS sendiri hanya mendukung
  VST 2.x (bukan 3.x) dan menyebut ReaPlugs termasuk plug-in yang dipakai
  saat mengembangkan/menguji dukungan VST-nya. Bitness harus cocok:
  host 64-bit ↔ ReaPlugs 64-bit.
  Bukti: https://woodley.biz/zoom/connectingreapertoobs.php ,
  https://www.knuckledustermusic.com/blog/reastream ,
  https://sekin.in/reastream-and-obs-how-to-route-reaper-audio-for-live-streaming/

## 2. Bagaimana audio receiver keluar ke host (mekanika VST2)

ReaStream adalah effect VST2 biasa dari sudut pandang host. Di mode
Receive, ia mengabaikan/mengganti input dan menulis audio hasil terima
UDP ke buffer output pada setiap panggilan proses. Praktik OBS
membuktikannya: user membuat source audio "korban" yang di-mute total
(gain minimum), lalu ReaStream sebagai filter VST2 di atasnya mengisi
audio DAW ke mixer OBS. Jadi AdiStudio tidak butuh source korban:
host memberi **input silence** dan mengambil output-nya sebagai channel
mixer "DAW Receiver".

Urutan host minimal yang harus diimplementasikan di helper:

1. **Temukan DLL**: scan folder lazim Windows (`%ProgramFiles%\VSTPlugins`,
   `%ProgramFiles%\Steinberg\VstPlugins`, `%CommonProgramFiles%\VST2`)
   untuk `reastream-standalone.dll`, plus tombol "pilih file manual".
   Validasi arsitektur PE (x64) dari header file **tanpa memuatnya** di
   proses utama; pemuatan kode plug-in hanya terjadi di helper.
2. **Muat di helper**: `LoadLibrary` + entry point `VSTPluginMain`
   (fallback `main`), panggil dengan host callback AdiStudio, terima
   pointer `AEffect`, cek magic `kEffectMagic` ('VstP').
3. **Host callback** (`audioMasterCallback`) minimal menjawab: versi host,
   sample rate, block size, time info (tempo/transport seadanya — DAW
   receiver tidak butuh transport akurat), `audioMasterIdle`,
   `canDo` untuk kemampuan yang benar-benar didukung, dan
   `audioMasterSizeWindow` bila editor minta resize. Callback lain
   kembalikan 0 (tidak didukung) — jangan pura-pura mendukung.
4. **Lifecycle dispatcher**: `effOpen` → `effSetSampleRate` (samakan
   dengan mixer AdiStudio, mis. 48000; sender DAW juga harus sama) →
   `effSetBlockSize` (512/1024) → `effMainsChanged` (resume) →
   loop proses → saat berhenti `effMainsChanged` (suspend) → `effClose`.
5. **Proses audio**: thread audio helper memanggil
   `processReplacing(effect, inputs, outputs, frames)` dengan buffer
   planar f32 per channel; input di-nol-kan, output diambil. Jumlah
   channel dibaca dari `numInputs`/`numOutputs` plug-in (jangan hardcode;
   ambil 2 channel pertama untuk stereo mixer, nol-kan sisanya, dan
   tangani plug-in yang melaporkan channel lebih sedikit). Hasilnya
   masuk ring buffer ke proses utama lalu ke channel mixer yang sudah
   ada (`push_reastream_audio`). Ini persis pola filter OBS
   (silence-kan output, `processReplacing`, salin output) — perilakunya
   dirujuk, kodenya tidak disalin (obs-vst GPL).
6. **Editor**: user wajib bisa mengatur Identifier + "Receive audio/MIDI"
   + Enabled di UI plug-in sendiri. Helper membuat jendela Win32 floating
   miliknya, `effEditGetRect` untuk ukuran, `effEditOpen` dengan HWND
   jendela itu, timer `effEditIdle` selama editor terbuka,
   `effEditClose` saat ditutup. Editor tidak di-embed ke egui (beda
   proses memang tidak bisa embed dengan aman; jendela floating adalah
   pola DAW juga).
7. **Persistensi state**: setelah user mengatur editor, simpan chunk
   opaque lewat `effGetChunk` (program/bank) ke profil AdiStudio dan
   pulihkan dengan `effSetChunk` sebelum resume pada sesi berikutnya —
   chunk tidak di-parse/diutak-atik. **Belum terverifikasi** apakah
   ReaStream menyimpan identifier/mode di chunk; ini wajib diuji di
   spike. Kalau tidak, fallback jujur: editor dibuka sekali tiap sesi
   atau identifier diatur ulang manual, dan UI AdiStudio menyatakan itu.
8. **MIDI**: ReaStream juga bisa membawa MIDI; untuk kebutuhan mixer,
   MIDI keluar plug-in boleh diabaikan (host tidak menyediakan
   `processEvents` keluar). Klaim fitur hanya audio.

Latensi tambahan jalur ini: 1 block proses + ring IPC (target 2–3 block,
±21–32 ms pada 512/48k di luar latensi jaringan ReaStream sendiri).
Angka ini estimasi desain, belum diukur.

## 3. Risiko crash dan isolasi proses terpisah

Memuat DLL plug-in = menjalankan kode native pihak ketiga di proses
host. OBS memperingatkan plug-in VST berjalan di dalam OBS sehingga
crash plug-in menjatuhkan OBS di tengah live. Untuk AdiStudio yang
sedang LIVE, in-process tidak dapat diterima. Desain wajib:

- **Satu helper process per instance plug-in**, di-spawn dan diawasi
  proses utama; heartbeat + watchdog; helper mati/hang → channel mixer
  jadi silence, UI menampilkan status error, tombol restart me-respawn
  helper dan memulihkan chunk state. AdiStudio tidak ikut mati.
- **Scan juga di proses buangan**: menginstansiasi plug-in saat scan
  bisa crash/hang; jangan pernah scan dengan memuat DLL di proses utama.
  Untuk ReaStream cukup deteksi nama file + validasi PE, tanpa instansiasi.
- **Job object Windows** agar helper ikut mati saat AdiStudio ditutup
  (tidak ada proses yatim yang terus memegang UDP/editor).
- **Kepercayaan user**: DLL yang dipilih user berjalan dengan hak user
  yang sama (bisa akses jaringan — memang dibutuhkan untuk UDP — dan
  file). Ini sama seperti DAW; UI harus memperingatkan hanya muat
  plug-in dari sumber resmi. Jangan klaim "sandbox": sandbox yang
  memblokir jaringan akan mematikan fungsi ReaStream.
- Threading: editor/dispatcher di thread UI helper (pompa pesan Win32),
  `processReplacing` di thread audio helper; jangan panggil dispatcher
  dari thread audio. Crate `vst` mendokumentasikan model dua thread
  (processing + UI) yang sama.

## 4. Crate host Rust: lisensi persis dan kelayakan

| Komponen | Lisensi | Relevansi / catatan |
|---|---|---|
| ReaPlugs / ReaStream (Cockos) | Proprietary freeware, "freely usable", tanpa hak redistribusi tertulis | User install sendiri; jangan bundel DLL |
| VST2 SDK (Steinberg) | Lisensi historis mengizinkan licensee membuat plug-in **dan host**, melarang distribusi teknologi antarmukanya; sejak Okt 2018 tidak ada lisensi baru | Jangan pakai/salin header SDK; lihat §5 |
| `vst-audio` (crate Rust + worker) | **MIT OR Apache-2.0**; notice worker menyertakan bagian BSD-3-Clause dan ISC | Host VST2 **dan** VST3 di worker process terpisah, editor floating milik worker, save/restore state opaque, scan di luar proses; klaim native execution terverifikasi di Windows x64; API Rust punya `BlockLane` realtime (submit block k, terima k−depth). Kandidat spike utama |
| `vst` (RustAudio/vst-rs) 0.4.0 | MIT (bukti sekunder dari proyek yang mengutip file-nya; verifikasi file LICENSE persis sebelum depend) | Implementasi VST2.4 plugin+host (`PluginLoader::load`, trait `Host`), tapi repo **archived**/tidak terawat. Cocok sebagai referensi API dan untuk membuat plug-in tes, berisiko sebagai dependensi jangka panjang |
| `vst3-host` 0.12 | **MIT** | Host VST3 saja (editor Win32, isolasi proses opt-in tapi di Windows "not exercised", embedded egui belum ter-cover CI). Berguna bila AdiStudio kelak mendukung plug-in VST3 umum; **tidak** membantu ReaStream |
| `vst3` 0.3.0 (bindings) | **MIT OR Apache-2.0**, binding hasil generate dari header SDK 3.8 MIT | Fondasi VST3 bersih bila menulis host VST3 sendiri |
| VST3 SDK 3.8 (Steinberg, Okt 2025) | **MIT** (sebelumnya dual GPLv3/proprietary + perjanjian tanda tangan) | Jalur VST3 sekarang bersih penuh, cukup sertakan notice |
| `vst3-sys` | **GPLv3** | **Hindari.** Ini yang membuat build VST3 NIH-plug jadi GPL; NIH-plug sendiri ISC tapi binding-nya GPL. Jangan tarik ke AdiStudio MIT |
| VeSTige / `aeffectx.h` (LMMS) | **GPL-2.0-or-later** | Header clean-room historis, tapi GPL: **jangan salin** ke AdiStudio MIT. Hanya bukti bahwa host clean-room pernah ada |
| obs-vst (OBS) | GPL (keluarga OBS) | Rujukan perilaku saja, jangan salin kode |
| `audio-plugin-host` (symdaw) | MPL-2.0, WIP, VST2 belum selesai, butuh VST SDK unduhan | Tidak direkomendasikan |
| Trademark "VST" | Merek Steinberg | Pakai sebutan nominatif seperlunya ("plug-in VST2"), jangan pakai logo/klaim afiliasi/sertifikasi |

Catatan kematangan `vst-audio`: sangat baru (rilis Python 0.2.0,
8 Des 2026; crate protocol 0.11.x di docs.rs). Sebelum diadopsi wajib
spike membuktikan: (a) cara membangun & membundel worker exe-nya di
installer AdiStudio (nama binary worker dan notice BSD/ISC-nya),
(b) editor floating ReaStream benar-benar bisa dibuka/diatur dari
worker, (c) state chunk ReaStream round-trip, (d) `BlockLane` stabil
di block 512/48k tanpa dropout, (e) audit `Cargo.lock` transitive
nol copyleft. Kalau satu saja gagal, fallback host sendiri di helper
(§2) tetap jalur yang sama dari sisi UX.

## 5. Apakah lisensi VST2 SDK mengizinkan host baru?

- Perjanjian lisensi VST2 SDK 2.4 (Jan 2006) memberi licensee hak
  memakai teknologi antarmuka VST2 untuk mengembangkan plug-in **dan/atau
  aplikasi yang bisa meng-host plug-in VST2**, serta menerbitkan produk
  atas nama sendiri; melarang menjual/mendistribusikan teknologi
  antarmuka/SDK-nya ke pihak lain.
  Bukti: http://www.synthedit.com/files/VST2_License_Agreement.pdf
- Steinberg menghentikan pemeliharaan SDK VST2 akhir 2013, dan sejak
  **Oktober 2018** SDK tidak tersedia lagi dan tidak ada perjanjian
  lisensi VST2 baru — termasuk untuk host saja. Pernyataan staf
  Steinberg di forum resmi: tidak mungkin melisensikan VST2 untuk
  pengembangan host baru; lisensi VST3 hanya mengizinkan dukungan VST3,
  "new products supporting VST2 are not allowed" di bawah rezim itu.
  Bukti: https://forums.steinberg.net/t/can-i-create-vst-2-support-for-host-application-vst-3-license/202012 ,
  https://forums.steinberg.net/t/vst-2-sdk-discontinued/201774
- Yang masih bisa dilakukan tanpa SDK: menulis definisi ABI fungsional
  sendiri (layout struct `AEffect`, nomor opcode dispatcher/host —
  fakta interoperabilitas) tanpa menyalin teks header Steinberg maupun
  header GPL VeSTige. Proyek host VST2 clean-room lain mengklaim dasar
  interoperabilitas (mis. DMCA §1201(f) AS / Pasal 6 EU Software
  Directive); klaim itu dari proyeknya sendiri, bukan putusan pengadilan,
  dan yurisdiksi user (Indonesia) tidak tercakup riset ini.
- **Posisi jujur untuk AdiStudio:** jalur ini "unofficial" dalam arti
  tidak berlisensi Steinberg dan Steinberg secara terbuka tidak
  menghendaki host VST2 baru; ia bukan pembajakan (tidak ada kode/binary
  Steinberg atau Cockos yang disalin/didistribusikan, plug-in milik user
  yang sah), tapi juga bukan "bersih berlisensi" seperti VST3 MIT.
  Keputusan menerima risiko keberatan Steinberg yang kecil-tapi-nyata
  ini ada di user; dokumen ini tidak menyatakannya ilegal maupun
  sepenuhnya aman. Mitigasi: tanpa SDK, tanpa logo/trademark, tanpa
  bundel Cockos, fitur diberi label kompatibilitas plug-in pihak ketiga.

## 6. Plug-in contoh open source untuk tes host (server/Wine)

Server ini Linux x86_64 dan `wine` tersedia; Cockos menyatakan ReaPlugs
support WINE. Urutan tes yang disarankan:

1. **Plug-in tes buatan sendiri (paling deterministik):** generator sine
   VST2 kecil memakai crate `vst` (`plugin_main!`) yang mengabaikan input
   dan mengeluarkan tone — meniru persis perilaku receiver. Build `.so`
   Linux untuk tes logika host di server, dan `.dll` Windows (target
   MSVC/MinGW) untuk tes di Wine + laptop. Lisensi kode tes milik
   AdiStudio sendiri; tidak didistribusikan sebagai produk VST2.
2. **ampli-Fe** (antonok-edm) — plug-in efek VST2 Rust, **MIT**, editor
   custom; `cargo build --release` menghasilkan shared library plug-in.
   Bagus untuk tes editor + parameter + proses audio nyata.
   Bukti: https://github.com/antonok-edm/ampli-fe/
3. **ReaStream asli di Wine:** unduh ReaPlugs 64-bit dari Cockos (untuk
   pengujian lokal, tidak dibundel), jalankan dua instance helper di
   Wine prefix yang sama — satu Send (identifier sama, local broadcast),
   satu Receive — buktikan editor terbuka, audio tone dari instance
   sender muncul di output receiver, dan chunk state round-trip.
   Catatan: perilaku UDP broadcast di Wine bisa beda dari Windows asli;
   hasil Wine adalah bukti parsial, verifikasi akhir tetap di laptop.
4. **Dexed** (GPL-3.0) — hanya bila menguji jalur VST3 (`vst3-host`):
   synth VST3 Windows/Linux yang umum dipakai contoh. Dipakai sebagai
   binary tes eksternal saja; kode/binary-nya tidak disalin/dibundel.
   Bukti: https://github.com/asb2m10/dexed
5. yabridge/Carla bisa jadi alat tes eksternal memuat DLL Windows di
   Linux host, tapi lisensinya tidak diverifikasi dalam riset ini —
   perlakukan sebagai alat tes saja, jangan bundel/salin.

## 7. Format receiver kompatibel dari riset publik terbaru

Tidak ditemukan. Pencarian Des 2026 untuk protokol/packet format/
receiver open source ReaStream dan pencarian persis `"58775" ReaStream`
tidak menghasilkan spec, implementasi receiver, maupun dokumentasi port
yang kredibel — hasil hanya panduan memakai plug-in resmi di OBS/DAW.
Kesimpulan RESEARCH_102 §1 tetap berlaku: format paket proprietary
Cockos, tidak terdokumentasi publik. Reverse-engineering dari capture
traffic sendiri tidak direkomendasikan sebagai dasar fitur (status
hukumnya belum terverifikasi, lihat RESEARCH_102). Receiver UDP
"ReaStream-style" AdiStudio yang sekarang ada boleh tetap ada sebagai
protokol sendiri, tapi tidak boleh diklaim menerima dari plug-in
ReaStream DAW asli sampai terbukti dengan tes melawan plug-in resmi —
dan bukti publik saat ini menunjukkan itu tidak akan cocok.

## 8. Rencana implementasi konkret (untuk tahap berikutnya, bukan sekarang)

1. Spike `vst-audio`: bundel worker, muat ampli-Fe + ReaStream (Wine),
   editor, chunk round-trip, BlockLane 512/48k, audit lisensi lockfile.
   Keputusan go/no-go berdasarkan hasil spike, bukan klaim README.
2. Bila spike gagal: helper `AdiStudio-VstHost.exe` tulisan sendiri
   sesuai §2–§3 (definisi ABI sendiri, IPC shared-memory ring,
   watchdog, job object).
3. UI AdiStudio: status deteksi ReaPlugs (ditemukan/tidak + path),
   tombol "Buka editor ReaStream", identifier ditampilkan dari state
   tersimpan, peringatan plug-in pihak ketiga, dan bila tidak terinstal:
   tautan unduhan resmi Cockos + instruksi install 64-bit. Jangan
   auto-download/auto-install binary Cockos dari AdiStudio.
4. Tes penerimaan: DAW (REAPER/FL) Send → AdiStudio Receive di laptop,
   meter mixer bergerak, rekaman/stream memuat audio DAW, cabut sender →
   silence bersih, kill helper saat LIVE → AdiStudio tetap jalan,
   restart AdiStudio → identifier/mode pulih dari chunk (atau keterbatasan
   dinyatakan di UI bila chunk tidak menyimpan).
5. `THIRD_PARTY_NOTICES.md`: notice crate yang benar-benar dipakai
   (MIT/Apache/BSD/ISC sesuai hasil audit), pernyataan trademark VST
   milik Steinberg dan tidak ada afiliasi, ReaStream/ReaPlugs milik
   Cockos dan tidak dibundel.

## Batas bukti (yang sengaja tidak diklaim)

- Lisensi persis crate `vst` hanya terbukti sekunder (MIT); file LICENSE
  repo archived-nya belum dibaca langsung dalam riset ini.
- `vst-audio` belum diuji dengan ReaStream; klaim Windows x64, editor,
  dan state berasal dari dokumentasi proyeknya (Des 2026), bukan tes kita.
- Apakah chunk state ReaStream menyimpan identifier/mode Receive:
  belum terverifikasi. Jumlah channel persis yang dilaporkan
  `reastream-standalone` ke host: belum diukur.
- Port/format paket ReaStream (termasuk 58775): tanpa bukti publik.
- Legalitas host VST2 clean-room di yurisdiksi user: tidak diputuskan
  riset ini; posisi Steinberg dan praktik interoperabilitas dicatat
  apa adanya di §5.
- Latensi dan beban CPU helper di laptop kentang: belum diukur.

## Sumber utama

- Cockos ReaPlugs: https://www.reaper.fm/reaplugs/
- Steinberg forum, VST2 host license: https://forums.steinberg.net/t/can-i-create-vst-2-support-for-host-application-vst-3-license/202012
- Steinberg forum, VST2 SDK discontinued: https://forums.steinberg.net/t/vst-2-sdk-discontinued/201774
- Perjanjian lisensi VST2 SDK 2.4 (salinan pihak ketiga): http://www.synthedit.com/files/VST2_License_Agreement.pdf
- Steinberg VST SDK (VST3 MIT): https://www.steinberg.net/developers/vstsdk/
- Crate `vst` docs: https://docs.rs/vst/latest/vst/
- `vst-audio` (PyPI, lisensi & worker): https://pypi.org/project/vst-audio/
- `vst_audio` docs: https://docs.rs/vst-audio/latest/vst_audio/
- `vst3-host` (MIT): https://github.com/HelgeSverre/rust-vst3-host
- `vst3` crate & lisensi SDK 3.8: https://hn.jakechampion.name/reader/https://micahrj.github.io/posts/vst3/
- VeSTige `aeffectx.h` GPL-2.0-or-later: https://raw.githubusercontent.com/LMMS/lmms/master/include/aeffectx.h
- Panduan ReaStream→OBS: https://woodley.biz/zoom/connectingreapertoobs.php , https://www.knuckledustermusic.com/blog/reastream , https://sekin.in/reastream-and-obs-how-to-route-reaper-audio-for-live-streaming/
- ampli-Fe (MIT): https://github.com/antonok-edm/ampli-fe/
- Dexed (GPL-3.0, tes VST3 saja): https://github.com/asb2m10/dexed
