# AdiStudio — Bedah Referensi wans-studio v1.6.8 (clean-room, interoperabilitas)

Tanggal: 2026-12-25. Dokumen ini sintesis dari bahan lokal yang sudah ada,
bukan audit baru yang menjalankan binary:

- `binary-audit/BINARY_AUDIT.md` (§1–§12, termasuk tahap 2 dan extract tahap 3)
- `binary-audit/out/*` (`pe-main.json`, `pe-setup.json`, `strings-main.txt`,
  `strings-setup.txt`, `stage2-arch.md`, `stage2-ui.md`, `stage2-files.md`,
  `extract-*.md/json`, dump string ASCII/UTF-16)
- `REFERENCE_INVENTORY.md` (90 baris item referensi + status fase 1.0.2–1.0.4)
- `AUDIT.md` fase 1.0.4 (termasuk backlog binary-audit dan tambahan §12)
- `screenshots/main-104.png` (AdiStudio 1.0.4, Wine demo, diinspeksi visual)

Aturan bedah: **analisis statis saja, binary tidak dijalankan**, tidak ada
decompile untuk menyalin kode, tidak ada ekstraksi/reuse aset, branding,
teks panjang, kredensial, token, stream key, atau rahasia protokol, tidak
ada bypass proteksi/lisensi/eligibility. Yang dicatat hanya fakta
antarmuka/komponen/format yang relevan untuk interoperabilitas dan
kesetaraan fungsi AdiStudio yang ditulis sendiri. Binary referensi tetap
di `binary-audit/downloads/` + `binary-audit/extracted/` untuk audit lokal
dan **tidak dimasukkan ke repo AdiStudio**.

Penanda bukti dipakai konsisten di seluruh dokumen:

- **[T] terbukti** — dari hash/ukuran/PE/string/inventaris file, atau dari
  AUDIT/screenshot AdiStudio 1.0.4.
- **[D] dugaan** — inferensi kuat dari gabungan bukti, belum dibuktikan
  langsung.
- **[X] tidak terbukti** — tidak bisa dipastikan tanpa menjalankan binary,
  perangkat fisik, atau akun nyata. Jangan dikarang jadi klaim.

---

## 1. Verifikasi aset (dihitung ulang sendiri, 2026-12-25)

Hash dan ukuran dihitung ulang dari file lokal di
`binary-audit/downloads/` dan `binary-audit/extracted/`, lalu dicocokkan
dengan `binary-audit/downloads/SHA256SUMS.txt` (335 byte,
SHA256 `13f2d18d4ac5ec256a608236b4aefd5ab0c964e2946db2bb880f88b0e819595e`):

| File | Ukuran (byte) | SHA256 terhitung | Cocok SHA256SUMS |
|---|---:|---|---|
| `TikTok-Studio-Rust-by-jiwandev-v1.6.8-Setup.exe` | 28.419.584 | `2a2d03131999274067c36e73a52a8cd3095276d032fe34cccb7722e8cf6550bb` | ✅ [T] |
| `TikTok-Studio-Rust-by-jiwandev-v1.6.8-Portable.zip` | 22.974.512 | `e4befa64d3d24e866592f7469e86a0a3ccfa65c7f84fc7214ff31bcd058e8c78` | ✅ [T] |
| `TikTok-Studio-Rust-by-jiwandev.exe` (di dalam Portable) | 15.882.752 | `38d9dc8dc55b6ab1a7833e78ad4b74c0b57e609a75c166608a9f3e3d4d0016d1` | ✅ [T] |

Catatan kejujuran [T, BINARY_AUDIT §1]: release v1.6.8 hanya punya 3 aset
(Setup, Portable, SHA256SUMS). Exe standalone yang tercantum di tabel
release notes tidak bisa diunduh terpisah (404); exe ber-hash persis itu
ada di dalam Portable.zip. Hash cocok hanya membuktikan file sama dengan
yang diumumkan penerbit — bukan bukti aman, bukan bukti klaim VirusTotal,
dan bukan bukti fungsi di akun/perangkat nyata [X].

Pembanding AdiStudio 1.0.4 [T]: `app/AdiStudio-Setup.exe` 18.095.803 byte,
SHA256 `088bba62ba0f64c29cd1a9bb43bc21841b3904989a4d4ac6815515ba615e98d0`
(dihitung ulang, cocok AUDIT.md). Screenshot pembanding
`screenshots/main-104.png` 142.943 byte.

---

## 2. Struktur installer / payload

### 2.1 Portable.zip [T]

147 file, 51.028.751 byte uncompressed. Pohon tingkat atas: exe utama,
`LICENSE` (GPL-3.0, 35.150 B), `NOTICE` (3.673 B), `README.md` (12.473 B),
`assets/soundboard/` (13 file: 12 WAV stereo 48 kHz 0,48–6,25 detik +
`CREDITS.md`), `bridge/` (113 file), `plugins/example-clock-overlay/`
(2 file), `scripts/extract_mediasdk_proto.js`, `tools/scrcpy/` (14 file).

- **Bridge JS**: 27 file sendiri, 616.395 B — `bridge.js`,
  `browser_source_preload.js`, `protocol_core.js`,
  `protocol/{boost_feed,ipc_browser,scene_visual,stream_audio}.js`,
  `rpc/{audio,auth,boost,feed,scene,stream}.js` (terbesar `rpc/scene.js`
  77.680 B), `runtime/` 13 modul (audio_capture,
  browser_page_permissions, browser_source, capture_guard, live_im,
  net_auth, preview_surface, reastream, scene_transition, soundboard,
  soundboard_monitor, soundboard_preload, visual_sources),
  `stage_runtime.ps1` — plus 86 file `node_modules` yang isinya hanya
  `protobufjs` 8.8.1 (BSD-3-Clause) + `long` 5.3.2 (Apache-2.0). Nama
  modul adalah fakta arsitektur; isi kode bridge tidak dibaca/disalin.
- **Tools Android terbundel** `tools/scrcpy/`: `scrcpy.exe` 817.479 B,
  `scrcpy-server` 734.514 B, `adb.exe` 8.680.600 B, DLL FFmpeg
  (`avcodec-63`, `avformat-63`, `avutil-61`, `swresample-7`), `SDL3.dll`
  5.747.590 B, `libusb-1.0.dll`, `AdbWinApi/AdbWinUsbApi.dll`, 2 PNG,
  `LICENSE.txt`; total ±27,1 MB — lebih dari separuh payload.
- **Tidak ada aset gambar UI aplikasi** [T]: satu-satunya aset media
  adalah 12 WAV soundboard. Tampilan digambar egui dari kode.
- **Config terbawa hanya** `plugins/example-clock-overlay/manifest.json`
  dengan kunci interoperabilitas `id, name, version, author, description,
  kind, entry` (+ `index.html` contoh). Tidak ada profil/config aplikasi,
  tidak ada MediaSDK, tidak ada `.runtime`, tidak ada sesi/kredensial di
  paket; semua dibuat/diunduh saat runtime.
- Entri zip DEFLATE, path backslash, tanggal 11–24 Des 2026 → rakitan
  manual, bukan output CI yang rapi [T/D]. Lockfile bridge masih
  menyebut versi 1.6.7 [T].

### 2.2 Setup.exe — installer kustom Rust, bukan NSIS [T]

- PE32+ GUI x86-64, linker MSVC 14.52, timestamp 2026-12-23 20:49:13 UTC,
  **unsigned** (certificate table kosong), DllCharacteristics `0x8160`
  (HIGH_ENTROPY_VA + ASLR + NX + TERMINAL_SERVER_AWARE; tanpa CFG).
- `.rdata` 25.278.464 B entropi 7,97 = payload terkompresi tertanam;
  overlay 0 byte. Installer adalah aplikasi egui stack yang sama
  (PDB `tiktok_studio_rust_setup.pdb`, VERSIONINFO "… Setup" 1.6.8).
- Format bundle terbukti dari extract statis (BINARY_AUDIT §12.2): satu
  stream raw-DEFLATE di `.rdata` mulai offset file 4.703.976,
  terkompresi 22.930.853 B, terdekompresi 51.036.226 B. Isi dekompresi:
  header magic `TTLB` + u32 LE jumlah entri (147); per entri u32 LE
  panjang path + path UTF-8 + u32 LE ukuran isi + isi mentah (kompresi
  hanya stream keseluruhan). Parser mengonsumsi tepat seluruh stream,
  sisa 0 byte. Ini dicatat sebagai fakta format untuk memahami paket,
  bukan untuk ditiru mentah-mentah.
- **Payload Setup identik persis Portable** [T, `out/extract-compare.md`]:
  147/147 file sama path dan SHA256, 0 beda, 0 eksklusif satu sisi.
  Installer tidak membawa file tersembunyi; Setup = Portable dibungkus
  TTLB+DEFLATE. MediaSDK absen dari keduanya.
- Perilaku install dari string [T]: anti path-traversal, folder temp
  `.ttl-setup-.tmp`, marker `.studio-lite-install` (isi [X]),
  `Uninstall.exe` adalah salinan Setup yang dipanggil `--uninstall`,
  default per-user `%LOCALAPPDATA%\Programs\…`, 6 tahap instalasi,
  env `TTL_SETUP_DIR/MENU/DESKTOP/UNINSTALL`, `TTL_UNINSTALL_PID/DIR`,
  `TTL_INSTALL_MARKER`.
- Persistensi [T]: shortcut Desktop + Start Menu dibuat via
  **PowerShell** (`WScript.Shell CreateShortcut`), entri uninstall via
  **reg.exe** ke
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\TikTokLiveStudioLite`
  (8 nilai: DisplayName/DisplayVersion/Publisher/InstallLocation/
  DisplayIcon/UninstallString/NoModify/NoRepair) — nama key warisan
  upstream, bukan nama produk. Uninstall membersihkan shortcut + key
  hanya bila InstallLocation cocok. Per-user, tanpa elevasi admin;
  ketergantungan PowerShell/reg.exe memperbesar permukaan AV/EDR dan
  bisa gagal bila policy memblokir PowerShell.

### 2.3 Yang tidak ada di paket [T]

MediaSDK TikTok, Electron/Node runtime, konfigurasi user, `.userdata`.
Semuanya diunduh/dibuat saat runtime (lihat §4). Jadi ukuran paket
28,4 MB Setup bukan ukuran instalasi akhir; runtime resmi yang diunduh
jauh lebih besar [D — ukuran persis hasil staging tidak terbukti statis,
X].

---

## 3. Teknologi / runtime / DLL

### 3.1 Exe utama [T, `out/pe-main.json` + BINARY_AUDIT §3]

- PE32+ GUI x86-64 (machine `0x8664`, subsystem 2), linker 14.52 MSVC,
  timestamp PE 2026-12-23 20:48:39 UTC, DllCharacteristics `0x8160`
  (ASLR+NX+HEVA, **tanpa CFG, tanpa ForceIntegrity**), **unsigned**,
  overlay 0, exports nol, delay imports nol.
- Sections: `.text` 11.158.528 (entropi 6,19), `.rdata` 4.196.864 (6,65),
  `.data` 4.608, `.pdata` 293.376, `.rsrc` 205.824 (7,98 — ikon PNG),
  `.reloc` 22.528. Entropi normal Rust release; tidak ada indikasi
  packer/obfuscator.
- Resources hanya ikon (type 3, 6 entri, 204.609 B), group icon, dan
  VERSIONINFO (FileDescription/ProductName "TikTok Studio Rust - by
  jiwandev", versi 1.6.8). **Tidak ada manifest (type 24)** → DPI
  awareness / requestedExecutionLevel tidak dideklarasikan; perilaku
  default Windows.
- Debug CodeView RSDS, PDB `TikTok_Studio_Rust_by_jiwandev.pdb` (nama
  saja; PDB tidak disertakan). Path build bocor di binary:
  `F:\tiktok-studio-rust\`, `C:\Users\jiwandev\.cargo\...` [T] — higiene
  rilis kurang.
- Rust **1.88** x86_64-pc-windows-msvc. Crate terfingerprint dari panic
  paths (53): eframe/egui/egui-winit/egui_glow/epaint/ecolor/emath
  **0.31.1**, winit 0.30.13, glow 0.16.0, glutin 0.32.3, accesskit
  0.17.1, arboard 3.7.0, image 0.25.10, qrcode 0.14.1, serde 1.0.230,
  serde_json 1.0.157, flate2 1.1.11, url 2.5.9, windows-core 0.58.0, dll.
  **Tidak ada crate capture/encoder/audio** (nokhwa/wasapi/cpal/
  openh264) di exe utama — media berat bukan di Rust UI.
- Modul sendiri terfingerprint (nama file saja): studio-app
  `app/{chatbox,diagnostics,downloads,host_notices,hotkeys,login,
  memory_guard,menu,navigation,phone_mirror,phone_wifi,plugins,
  remote_api,scene_tools,soundboard,startup,studio_mode,tts,tutorial,
  wishes}`, `app/docks/{audio_mixer,live_feed,panels,widgets}`,
  `app/settings/{audio,automation,broadcast,mod,source_edit,sources}`,
  `app/state/{actions,mod,sync,workers,workers/surface,
  workers/virtual_camera}`, `obs_model/{audio,live_feed,obs_import,
  profile,scene}`, `win_preview/{composer,media,pool,win32}.rs`;
  studio-core `{authenticode,bridge_client,runtime_guard,zip_extract}`,
  `engine_updater/{download,mobile_cast,mod,nsis,winhttp}`.

### 3.2 Imports: 33 DLL, semua sistem Windows + CRT dinamis [T]

KERNEL32 (117), USER32 (109), GDI32 (19), ws2_32 (16), WINHTTP (12),
WINTRUST (10), VCRUNTIME140 (9), oleaut32 (8), OPENGL32 (7),
uiautomationcore (6), imm32 (6), ole32 (6), pdh (5), WINMM (4), ntdll
(4), dwmapi (3), COMCTL32 (3), ADVAPI32 (3), shell32 (2), CRYPT32 (2),
dxgi (1: CreateDXGIFactory1), d3d11 (1: D3D11CreateDevice), bcrypt (1),
shlwapi, uxtheme, api-ms-win-crt-*.

Konsekuensi yang terbukti dari import table:

- **CRT dinamis**: butuh VCRUNTIME140.dll / VC++ Redistributable; di
  Windows bersih tanpa redist, exe bisa gagal start. AdiStudio 1.0.4
  static CRT (AUDIT: tidak ada import VCRUNTIME/MSVCP/api-ms-win-crt)
  — keunggulan nyata AdiStudio di laptop kentang.
- **Tidak ada mfplat/mfreadwrite** → Media Foundation tidak dipakai
  langsung exe utama; d3d11/dxgi hanya device/factory (preview
  composer), OPENGL32 untuk egui glow.
- WINTRUST+CRYPT32 (WinVerifyTrust, CryptCATAdmin*, CertGetNameString)
  = verifikasi Authenticode file yang diunduh (engine), bukan signing
  diri sendiri; ada string penolakan publisher tidak tepercaya.
- ADVAPI32 hanya RevertToSelf, ImpersonateAnonymousToken,
  SystemFunction036. **Tidak ada Reg\* import** di exe utama, tidak ada
  DPAPI/CryptProtectData, tidak ada SetWindowsHook → persistensi
  registry hanya dari installer; sesi cookie tanpa enkripsi at-rest
  terbukti; tidak ada bukti keylogger/autostart tersembunyi.
- KERNEL32 (CreateProcessW, CreateNamedPipeW, CreateFileMappingW/
  MapViewOfFile, LoadLibrary*, OpenProcess/TerminateProcess,
  Process32First/Next, K32GetProcessMemoryInfo) + USER32 (PrintWindow,
  EnumWindows, SetLayeredWindowAttributes, SetWindowDisplayAffinity)
  = orkestrasi proses anak, IPC named pipe + shared memory, monitoring
  proses, overlay/pop-out click-through, capture window.
- pdh = performance counters CPU/GPU; ws2_32 = socket remote lokal;
  WINHTTP = unduhan HTTPS update/engine.

### 3.3 Arsitektur proses sebenarnya [T gabungan import+string+nama file]

1. **Exe Rust egui 15,88 MB** = UI + state profil JSON + orkestrator.
   Bukan encoder/capture/chat.
2. **Bridge JS** (27 file + protobufjs) dijalankan host Electron resmi
   TikTok dengan `ELECTRON_RUN_AS_NODE=1` [T string]. RPC
   auth/feed/scene/stream/boost/audio, runtime live_im (chat/gift),
   browser_source, reastream, soundboard, visual_sources.
3. **MediaSDK resmi TikTok 1.41.2** diunduh saat runtime dari
   `tiktok.com/tos-live-studio/releases/.../1.41.2/win32-x64/...`
   (MD5 + Authenticode publisher diverifikasi, ekstrak installer NSIS
   resmi, staging ke `.runtime`; paket Camera/Browser/Mobile Casting
   terpisah) = capture, encode, stream, chat platform. Komponen
   terfingerprint: `MediaSDK_Server.exe`, `browser_visual_source.dll`,
   `bytelink_visual_source.dll`, `reastream-standalone.dll`,
   `effect.dll`, crash reporter/elevation service TikTok.
4. **IPC Rust↔bridge**: dua named pipe `\\.\pipe\ttl_req_*` /
   `ttl_res_*`, env `TTL_REQ_PIPE`/`TTL_RES_PIPE`/`TTL_PIPE_SECRET`
   (nama saja), RPC antrean+timeout, timeout engine 120 detik [T].
   Shared memory diimpor, tujuannya [X] (dugaan piksel preview).
   Framing persis, format suffix pipe, kekuatan secret: [X].
5. **scrcpy 5.1 + adb + FFmpeg 9.1 + SDL3 3.4.22 + libusb** = jalur
   samping Android USB/Wi-Fi/phone camera.
6. **Remote web tertanam**: bind 127.0.0.1/0.0.0.0, `GET
   /api/status|scenes`, `POST /api/action`, `WS /ws?token=`, 12 aksi,
   Bearer/X-API-Token wajib non-empty [T]; port default [X]; HTTP polos
   + token di query = risiko LAN yang harus dianggap sensitif.

Kesimpulan teknologi: menyebutnya "Rust" adalah branding. Stack nyata =
UI Rust egui + bridge JavaScript + MediaSDK C++/Electron host resmi
TikTok + scrcpy/FFmpeg [T]. AdiStudio tidak meniru jalur runtime tertutup
itu; AdiStudio clean-room Rust sendiri (capture/encode/audio sendiri,
MF hardware path di Windows) — konsekuensinya ada di tabel §8.

Domain publik terfingerprint [T]: `webcast.tiktokv.com`,
`api16-normal-c-alisg.tiktokv.com`, `p16-webcast.tiktokcdn.com`,
`*.tiktok.com/.tiktokv.com/.tiktokcdn.com/.bytelemon.com`,
`shop.tiktok.com/streamer/welcome` (Boost), `support.tiktok.com`,
GitHub API release wans-studio (update), `api.github.com/repos/
Genymobile/scrcpy/releases/latest`, `raw.githubusercontent.com/
WaGi-Coding/tiktok-gift-ids/<commit>/gift-ids.json` (katalog gift pihak
ketiga, commit dipin), `jiwandev.my.id`, `sociabuzz.com/jiwanff/tribe`.
Tidak ada domain acak mencurigakan di luar ekosistem itu [T statis];
perilaku runtime bridge/MediaSDK tetap [X].

Lisensi ringkas [T]: payload memuat LICENSE GPL-3.0 + NOTICE, tetapi
NOTICE mengganti URL repo sumber asli ke repo wans-studio dan repo publik
tanpa source → distribusi binary GPL tanpa Corresponding Source tetap
belum sembuh. Komponen terbundel campuran Apache-2.0 (scrcpy/adb),
LGPL/GPL FFmpeg (build persis [X]), zlib SDL3, LGPL libusb, BSD-3
protobufjs; teks lisensi FFmpeg/SDL/libusb/adb tidak terpisah di zip,
crate Rust/font tanpa THIRD_PARTY_NOTICES. Untuk AdiStudio: jangan salin
kode/aset/bridge/soundboard/NOTICE mereka; scrcpy boleh dibundel resmi
dengan notice (sudah dilakukan AdiStudio sejak 1.0.3).

---

## 4. String UI / menu / dialog

Sumber: `out/strings-main.txt`, `out/stage2-ui.md` (katalog 560 baris),
REFERENCE_INVENTORY 90 baris. Label pendek dicatat sebagai fakta
antarmuka; teks panjang/tutorial mereka tidak disalin. Pembagian persis
item ke menu mana sebagian [X] (dump string tidak membawa penanda menu).

### 4.1 Layar utama [T label]

- Menu bar 6: Berkas/Sunting/Tampilan/Panel/Alat/Bantuan =
  File/Edit/View/Docks/Tools/Help. Bar atas fitur cepat: Kamera &
  Perangkat/Camera & Devices, Audio, Widget LIVE/LIVE Widgets, Remote,
  Extension Hub, Tutorial, Docs.
- Item menu terfingerprint: Atur siaran/Manage Broadcast, Akun
  TikTok/TikTok Account, Ekspor/Impor cadangan profil, Pengaturan,
  Keluar, Ganti scene otomatis/Auto-Scene Switcher, API kendali jarak
  jauh/Remote Control API, Kelola plugin/Plugins Manager, Segarkan
  perangkat/Refresh Devices, Pembaruan aplikasi, Diagnostik LIVE,
  Pintasan keyboard, Engine dan pembaruan, Tentang, Notifikasi/Alert,
  Penghitung/Counter, Timer, Viewer Wishes, Boost Cards.
- Menu Tampilan: Urungkan/Undo, Ulangi/Redo, Aktifkan pratinjau,
  Tampilkan kisi/Show Grid, Pratinjau hemat daya/Low Power, Mode
  performa game (pratinjau 10 FPS), Mode hemat/Eco, Sesuaikan
  jendela/Scale to Window, Ukuran asli (100%), Horizontal/Vertikal,
  Mixer audio vertikal, Pisahkan/Gabungkan Live Feed, Atur ulang panel,
  Scene baru (+ from Template), Ubah nama scene, Ekspor/Impor scene.
- Konteks source (klik kanan): Properti, Filter, Salin/Tempel filter,
  Urutan, Gandakan, Tampilkan/Sembunyikan, Kunci posisi, Kunci rasio,
  Hapus, Transformasi, Naikkan/Turunkan.
- Dock: Scenes (Landscape 16:9 / Portrait 9:16 / Dual, Duplicate, Move
  Up/Down, Remove, Import), Sources (Tambah sumber, Remove, Properties,
  Move up/down, kotak cari), Kanvas (Preview/Program, Studio Mode,
  Transisi Cut/Fade/Slide/Swipe/Fade to Color + ms, zoom %, Crop, safe
  area 16:9 & 9:16), Audio Mixer (Microphone, Desktop Audio, App
  Audio, Mute/Unmute, dB), Live Feed (All/Chat/Gifts/Activity, input
  "Say something..."), Controls, status bar (LIVE/REC, bitrate, drops,
  CPU/GPU, banner update [D susunan]), pop-out Live Feed dan Studio
  Preview terpisah (F11 fullscreen).
- Controls [T]: Masuk/Sign In (tombol LIVE terkunci "Masuk terlebih
  dahulu/Sign in first" sebelum login), Mulai LIVE/Start Streaming,
  Akhiri LIVE/Stop Streaming + konfirmasi, Atur siaran, Pause LIVE
  lokal (layar jeda per orientasi + mute, stream tetap jalan), rekam,
  replay buffer, Studio Mode, Boost/Refresh/Account, Settings.
- Visual [T dari inventaris screenshot + string]: bilingual ID/EN penuh
  berpasangan di semua modul, Welcome pilih bahasa + skala UI
  100/110/125/150% (Ctrl+0 reset), font antarmuka sistem + tombol
  Bawaan, host notices melayang, slider track kontras/isi biru, tema
  Broadcast Dark, snap merah, lock merah/amber, selection outline +
  handles + label nama/ukuran. Layout/warna/default persis per kontrol:
  sebagian [X] dari bedah statis (butuh screenshot berdampingan).

### 4.2 Dialog & jendela: 26 terfingerprint [T nama/label]

Welcome (bahasa+skala), Tutorial 2 kolom ±780×480 dengan pencarian,
Pengaturan 9 tab, Sign In QR/browser, Akun TikTok (switch profil),
Manage Broadcast/Atur siaran (judul, kategori/topik, tag game, Boost
Cards, slider bitrate), Boost Cards, Viewer Wishes (+ Add Gifts),
Goody Bag lokal, Alert Box (+ custom CSS), Chatbox/Counter/Timer
(Widget LIVE), Extension Hub, Kamera & Perangkat dengan **5 popup HP
terpisah** (Android USB, Android Wi-Fi, Direct USB Webcam Android 14+,
Cast iPhone USB, Cast iPhone AirPlay + cek Bonjour), Soundboard,
ReaStream DAW, Remote Control QR, API kendali jarak jauh, Kelola
plugin, Ganti scene otomatis, Diagnostik LIVE, Engine dan pembaruan,
Pembaruan aplikasi, Pintasan keyboard, Tentang, Studio Preview
terpisah, pop-out Live Feed (header 3 baris, pin always-on-top,
transparansi, click-through Ctrl+Shift+L, Pinned Join Bar).

### 4.3 Sembilan tab Pengaturan [T]

Umum, Siaran, Keluaran, Audio, Video, Adaptif, Pintasan, Pembaruan,
Tentang (EN: General/Stream/Output/Audio/Video/Adaptive/Hotkeys/
Updates/About) — nama dan urutan ini sudah sama persis di AdiStudio
1.0.4 [T dua sisi]. Isi terfingerprint antara lain: bahasa + skala UI +
font sistem (Umum), akun/broadcast (Siaran), encoder + bitrate
video/audio + folder/format rekam + replay buffer (Keluaran), perangkat
+ multi-track + loudness (Audio), dimensi canvas/FPS (Video),
auto-adapt tangga resolusi/bitrate + adaptive lock (Adaptif), hotkey
bindable (Pintasan), cek update + Unduh & Pasang Update + lewati versi
(Pembaruan), versi/lisensi (Tentang).

### 4.4 Skema data [T nama kunci; nilai default sebagian X]

`obs_studio_profile.json` (+ tmp/backup/`corrupt-*.json` untuk pemulihan
profil rusak), ObsProfile 60 field (±46 nama terfingerprint),
ObsLayer 64 field, ObsAudioChannel 21 field, HotkeyMap 24 aksi, flag
migrasi `*_migrated`, impor OBS/Streamlabs + bundle + redaksi token saat
ekspor. Kunci terfingerprint antara lain `ui_scale_percent`,
`skipped_app_update`, `video_codec_name`, `audio_bitrate_kbps`,
`auto_adapt_enabled`, `dual_canvas_enabled`, `replay_buffer_*`,
`auto_scene_rules`, `chatbox_message_limit`, `wishes_horizontal`,
`popout_*` (always_on_top/transparent/opacity/click_through/pos/size),
`pin_join_bar_bottom`, `alert_custom_css`, `tts_blocked_users`,
`capture_cursor`, `forbid_game_inject`. Nama kunci dicatat untuk
observasi kompatibilitas, bukan untuk menyalin format mentah-mentah;
AdiStudio memakai nama kunci sendiri (±50 field di 1.0.4 [T AUDIT]).

---

## 5. Alur LIVE / chat

Alur end-to-end yang terbukti statis [T, stage2-arch §3]:

1. **Startup**: UI egui naik, profil JSON dimuat (dengan pemulihan
   corrupt), cek engine; Welcome bahasa/skala pada jalan pertama;
   cek update diam-diam ±4 detik setelah Welcome + Check Engine,
   ditunda saat LIVE/record [T string].
2. **Engine**: bila `.runtime` belum ada/kedaluwarsa, installer resmi
   TikTok 1.41.2 diunduh via WINHTTP, MD5 dicocokkan, Authenticode
   publisher diverifikasi (string penolakan publisher tidak tepercaya
   ada), NSIS resmi diekstrak, distaging, diaktifkan sebagai `.runtime`;
   paket Camera/Browser/Mobile Casting terpisah. Peringatan menutup app
   resmi agar "GPU hooks and session cookies do not conflict" [T].
3. **Login & sesi**: QR / jendela login browser terisolasi domain
   `*.tiktok.com`, hanya cookie sesi disimpan (klaim string UI),
   `.userdata` meniru AppData TikTok LIVE Studio, peringatan password
   prompt dari tiktok.com. Tidak ada DPAPI terbukti → cookie at-rest
   tanpa enkripsi aplikasi [T import]. Switch account terfingerprint;
   jumlah profil persis (inventaris menyebut s.d. 12 dari [U]) tidak
   terfingerprint di string v1.6.8 yang dikatalogkan [X].
4. **Manage Broadcast**: judul, kategori/topik, tag game, cek Boost
   Cards/promosi sebelum LIVE, slider bitrate + recommended/auto-apply.
5. **Go LIVE**: UI → ObsProfile JSON → bridge RPC `mediasdk.*` →
   MediaSDK `.runtime` → TikTok. Dual Canvas: output kedua portrait
   bila TikTok memberi URL stream kedua, fallback landscape bila tidak
   [T string]. Eligibility akun menentukan hasil; issue publik "live
   room rejected 10011" menunjukkan jalur ini bisa ditolak platform
   [T inventaris]. Pause LIVE bersifat lokal (layar jeda + mute,
   koneksi tetap), bukan pause server.
6. **Chat/gift balik**: event platform masuk lewat bridge `live_im` →
   Live Feed (chat/follow/gift/share/join/like, kartu event, filter
   All/Chat/Gifts/Activity, kirim chat dari input bawah), pin/unpin
   comment lokal, klik angka viewer → hingga 20 nama penonton dari
   join/leave, Goody Bag lokal (undian penonton unik dari chat, tanpa
   koin/API), Viewer Wishes + Add Gifts (katalog dari gift-ids.json
   commit dipin), Alert Box + custom CSS + suara per event, Chatbox
   overlay, Counter/Timer, TTS SAPI + banned words, host notices.
   LIVE Summary pasca-stream tidak terfingerprint eksplisit di string
   v1.6.8 yang dikatalogkan [X — ada di inventaris [U]].
7. **Update**: app cek GitHub Releases latest, tab Pembaruan, "Unduh &
   Pasang Update" untuk Setup (portable diarahkan ke GitHub), lewati
   versi; koreksi tahap 2: update app diverifikasi SHA256 terhadap
   SHA256SUMS dari kanal yang sama (tetap unsigned — kepercayaan hanya
   HTTPS GitHub + hash sekanal). scrcpy diverifikasi digest GitHub +
   backup `tools/.scrcpy_previous`; gift-ids hanya pin commit + HTTPS.
   Rantai kepercayaan terlemah = update app + gift-ids, bukan engine.

Yang tegas tidak terbukti di alur ini [X]: urutan spawn proses persis,
framing IPC, perilaku runtime bridge/MediaSDK, isi `.userdata`,
telemetri TikTok, kekuatan token remote, apakah update benar-benar
memeriksa hash sebelum menjalankan installer baru, dan semua fungsi di
akun nyata (eligibility, dual output, gift nyata, Boost pembelian).

---

## 6. Capture / audio / encoder

Semua jalur berat ada di MediaSDK resmi, bukan di Rust/bridge [T]:

- **Capture**: Display/Window/Game Capture (tutorial ID/EN), WGC dengan
  yellow border + BitBlt tanpa border, Clean Game Only auto-trim
  emulator, `forbid_game_inject` (anti-inject untuk game tertentu),
  capture card + taut audio HDMI, kamera dengan pilihan resolusi/FPS di
  Properties, chroma key, LUT, face beauty (`faceSlim`, beauty),
  sticker AR, browser/bytelink visual source DLL dari engine,
  image/slideshow/text/color/media/group/nested scene, plugin overlay,
  hot-reload source. Kualitas/akurasi tiap filter di perangkat nyata:
  [X].
- **Audio**: mixer global Mic/Desktop/App Audio, advanced properties
  (monitoring Off/Only/And Output, balance, sync offset, downmix
  mono), noise gate (close/open threshold, attack, hold, release),
  compressor Simple+Expert (threshold/ratio/attack/release/output
  gain, gain reduction meter), limiter, EQ, auto makeup gain/loudness
  (preset broadcast, limiter −1,5 dB, headroom +18 dB tertera),
  auto-ducking sidechain + per-scene binding, multi-track recording
  T1–T6, soundboard 12 pad + custom multi-format, ReaStream (UDP
  58710 terfingerprint di tahap 2; inventaris lama menyebut 58775 —
  yang terbukti string v1.6.8 adalah 58710), VU segmented −60..0 dB,
  double-click reset 0.0 dB, drag/click dB. Klaim VU 60 FPS dan gain
  maks +18 dB persis: tertera di notes/string, tidak terukur statis
  [X].
- **Encoder/stream/record**: H.264/HEVC Auto, string NVENC/AMF (QSV
  juga disebut di inventaris), bitrate slider + recommended/auto-apply,
  auto-adapt tangga 1080p60→1080p30→720p60→720p30→480p30 tertera,
  adaptive lock bitrate/resolusi, recording, replay buffer (durasi,
  enable), virtual camera worker + string OBS virtual camera,
  auto-scene switcher rules, status drops/FPS/CPU/GPU. Preset tertera
  saja: 720p/1080p, portrait 720×1280→1080×1920, saran 12.000–16.000
  kbps @1080p60, dual split; tabel preset lengkap [X]. Encoder mana
  yang benar-benar aktif di laptop tertentu: [X] tanpa menjalankan.
- **Mobile**: Android USB/Wi-Fi, iPhone USB/AirPlay + Bonjour, scrcpy
  terbundel + cek update scrcpy, phone camera lensa/rotasi/mic, string
  USB driver signer/zadig. Notes referensi sendiri mengakui perangkat
  fisik dan Dual Output belum terverifikasi [T inventaris].

---

## 7. Performa

- **Pembagian beban** [T]: UI/state di Rust egui, RPC di bridge JS,
  capture/encode/audio/stream di MediaSDK, Android di scrcpy/FFmpeg.
  Klaim "hemat CPU/GPU/RAM vs Electron" masuk akal secara arsitektur
  untuk UI-nya, tetapi proses total mencakup host Electron + MediaSDK;
  angka RAM/CPU nyata tidak bisa dibuktikan statis [X]. Klaim 274 tes
  Rust + 206 tes Bridge + clippy 0 warning juga tidak terverifikasi
  tanpa source [X].
- **Memory guard** [T]: modul `app/memory_guard.rs`, thread
  `ttl-memory-guard`, `memory.log` dengan field `pressure=`,
  `editor_pid=`, `tree_private_bytes=`, `tree_working_set_sum_bytes=`,
  `physical_available_bytes=`, `physical_total_bytes=` → memantau pohon
  proses (Rust+bridge+engine) terhadap RAM fisik. Import pendukung
  K32GetProcessMemoryInfo, GlobalMemoryStatusEx,
  SetProcessWorkingSetSizeEx. Ambang dan tindakan persis: [X].
- **Mode hemat** [T string]: Eco Mode menjeda preview saat LIVE dan
  membatasi preview offline; Low Power Preview / Game Performance Mode
  mengurangi animasi UI + membatasi preview editor 10 FPS; reduce
  motion terpisah; preview otomatis dikurangi saat batas performa/sesi
  output aktif; cache preview terbatas; browser overlay nonaktif
  dikurangi.
- **Diagnostics** [T]: 20 sampel terbaru + hingga 360 snapshot menit di
  memori (tetap ada setelah LIVE), kolom detik/encoder FPS/video+send
  kbps/paket/drops/delay ms/CPU%/GPU%/screen check/event, target
  resolusi@fps/kbps, CPU/GPU "from SDK or Windows", room ping, FPS
  Preview/Program lokal, PDH GPU Engine + GPU Process Memory, rincian
  per proses, Copy report (redaksi bawaan [X]).
- **Risiko performa/keandalan referensi** [T]: CRT dinamis (gagal start
  tanpa redist), unsigned (SmartScreen), tanpa manifest DPI, tanpa CFG,
  sesi cookie tanpa DPAPI, update app unsigned, remote HTTP polos +
  token query di LAN, DLL engine dimuat dinamis dari folder per-user
  writable (DLL planting bila search order longgar — pemakaian
  LOAD_LIBRARY_SEARCH_* [X]), path build bocor.

---

## 8. Temuan vs AdiStudio 1.0.4 (kekurangan konkret terbukti)

Acuan AdiStudio: AUDIT.md fase 1.0.4 + backlog binary-audit + tambahan
§12, REFERENCE_INVENTORY status 1.0.4, dan `screenshots/main-104.png`
yang diinspeksi langsung. Hanya kekurangan yang punya bukti tertulis/
visual yang dicatat sebagai kekurangan; sisanya ditandai [X] tidak
terbukti — bukan dugaan yang disamarkan jadi temuan. Status yang sudah
sama/unggul disebut supaya tabel tidak berat sebelah.

### 8.1 Visual

| Temuan referensi [T] | AdiStudio 1.0.4 | Bukti |
|---|---|---|
| Menu bar 6: File/Edit/View/Docks/Tools/Help + bar atas Kamera & Perangkat/Audio/Widget LIVE/Remote/Extension Hub/Tutorial/Docs | Menu bar 8: File/Edit/View/Docks/**Scenes/Sources**/Tools/Help; bar fitur cepat terpisah tidak terlihat di screenshot | `main-104.png` baris atas [T visual] |
| Controls dock label penuh terbaca | Label Controls **terpotong di tepi kanan** pada lebar jendela screenshot: "Start Strea…", "Start Reco…", "Start Virtual Camera" mepet tepi | `main-104.png` kanan bawah [T visual]. Catatan: ini bukti pada ukuran jendela screenshot Wine; apakah terpotong juga di resolusi laptop Ximena [X] |
| Canvas referensi 1920×1080 \| 60 FPS (inventaris screenshot) | Canvas **1280×720 \| 30 FPS**, status "Target 4628 kbps · 30 FPS" — jujur untuk laptop kentang, tapi belum setara target referensi | `main-104.png` bawah canvas + status bar [T visual]; inventaris #7 |
| 26 dialog terpisah, termasuk Extension Hub dan 5 popup HP sebagai dialog sendiri; Live Feed settings kaya (filter/suara per event/CSS di dock); diagnostik tabel sampel | Sebagian besar dialog ada, tetapi **Extension Hub dan 5 popup HP belum persis sebagai dialog terpisah** (fitur ada di Ekstra), **Live Feed settings belum selengkap referensi**, **diagnostik tabel sampel belum** | AUDIT 1.0.4 "ADA TAPI BEDA / belum" [T] |
| Config ObsProfile 60 field, portrait_layers per scene | Config ±50 field nama kunci sendiri, **orientasi global bukan portrait per scene** | AUDIT 1.0.4 [T] |
| Bilingual ID/EN penuh, bahasa+skala di Welcome dan Pengaturan, font sistem + Bawaan, 9 tab nama+urutan persis, istilah Sunting/Segarkan perangkat/Mulai-Akhiri LIVE/Atur siaran/Widget LIVE/Extension Hub/Kamera & Perangkat | **Sudah sama** di 1.0.4: string table 80+ kunci dua bahasa teruji kelengkapan, bahasa+skala di Welcome + Pengaturan Umum, Ctrl+0, font sistem dari folder font OS + Bawaan, 9 tab persis | AUDIT 1.0.4 PERSIS TERBUKTI [T] |
| Tanpa aset gambar UI (digambar kode) | Sama: visual egui dari kode, tanpa aset gambar UI | BINARY_AUDIT §12 + AUDIT §12 [T] |
| Layout/warna/default persis per kontrol | Kesetaraan piksel per dialog **tidak terbukti** dari bahan ini; butuh screenshot berdampingan per dialog | [X] stage2-ui §11 |

Screenshot 1.0.4 juga membuktikan yang sudah jalan secara visual [T]:
Live Feed dock kanan (Status Offline, Viewers/Likes 0, Recording Off,
Stream bitrate 0 kbps, Canvas Landscape-30 FPS, Alert Box + Viewer
Wishes tercentang, Connect Live Feed, input chat + Send, peringatan
unofficial oranye), Scenes Landscape/Portrait + Main/Be Right Back +
Double Layout + template, Sources dengan search + eye/lock per baris
(Text 4, Video Capture Device 3, Display Capture 2, Background), Audio
Mixer Desktop Audio + Mic/Aux dengan meter dan peringatan jujur "No
output device for loopback"/"No microphone found" (lingkungan Wine),
Scene Transitions Fade 300 ms, status bar "RAM 2990/7998 MB free,
AdiStudio 194 MB, guard Normal", tombol Settings + Stream Key. Tidak
ada tofu/overlap selain pemotongan label Controls di atas [T AUDIT +
visual].

### 8.2 LIVE / chat

| Temuan referensi [T] | AdiStudio 1.0.4 | Bukti |
|---|---|---|
| LIVE/chat/gift dijalankan MediaSDK resmi headless; login QR/browser → cookie `.userdata` | Jalur platform sendiri unofficial untuk akun Ximena; **belum terbukti di akun nyata**: QR scan, create room/eligibility, chat/gift/follow/like nyata, chat send, alert/wishes/pin/goody bag saat LIVE, Pause LIVE saat LIVE, dual LIVE | AUDIT 1.0.4 HANYA LAPTOP-AKUN; inventaris #52–#66 LAPTOP [T bahwa belum terbukti] |
| Boost Cards + pembelian Promote di ekosistem resmi; Viewer Wishes gift-bar resmi; multi-guest invite | **Boost purchase native tidak ada** (handoff web resmi + panel handoff), **Viewer Wishes gift-bar resmi tidak ada** (lokal dari chat + panel handoff), **multi-guest invite native tidak ada** (guest RTMP + panel handoff) | AUDIT 1.0.4 "Still different / not proven" [T] |
| Metadata Manage Broadcast sebelum LIVE; mid-live tidak terfingerprint jelas | Judul mid-live via `room/update_room` + verifikasi room/info sudah diimplementasikan server, **penerimaan akun/region/signing belum terbukti**; kategori/topik best-effort berlabel jujur | AUDIT 1.0.4 Implemented + Still different [T] |
| LIVE Goal tidak terfingerprint di referensi v1.6.8 | AdiStudio justru punya LIVE Goal resmi (commit/pin/get) teruji unit server; penerimaan live belum terbukti — bukan kekurangan vs referensi, tapi belum terbukti | AUDIT 1.0.4 [T] |
| Signing ditangani runtime resmi; sesi cookie tanpa DPAPI | AdiStudio: tidak ada signer clean-room, read-path tanpa signer + msToken sesi sendiri, sesi tidak dikirim ke signer pihak ketiga; write terproteksi signing **bisa ditolak platform** | AUDIT 1.0.4 Signing [T] |
| Pin comment, Goody Bag lokal, viewer list, alert CSS preset, chatbox/counter/timer, TTS, remote 12 aksi, hotkey 24 bindable | Sudah ada dan teruji server sejak 1.0.2–1.0.4 (pin/viewer list lokal dari event nyata, preset CSS, chatbox/counter, TTS SAPI, remote 12 aksi token wajib, hotkey 24 click-to-bind) | AUDIT 1.0.2 + 1.0.4 [T] |
| Dual Canvas fallback satu output; handoff panel resmi tidak ada di referensi | Dual encode terbukti server, Dual LIVE akun [X]; handoff Stream Deck localhost terbukti mock loopback, Studio asli [X laptop] | AUDIT 1.0.4 [T/X] |

Inti kekurangan LIVE/chat AdiStudio yang terbukti bukan UI-nya,
melainkan **bukti akun nyata yang belum ada** dan tiga fungsi native
yang memang tidak ada (Boost purchase, Wishes gift-bar, multi-guest
invite) — semuanya dinyatakan jujur di UI/AUDIT, tanpa dummy [T].

### 8.3 Capture / kamera / audio

| Temuan referensi [T] | AdiStudio 1.0.4 | Bukti |
|---|---|---|
| Capture/encode/audio berat di MediaSDK: WGC/BitBlt, game capture anti layar hitam, capture card HDMI + auto-link, kamera format/FPS, chroma/LUT/face beauty/AR | Implementasi sendiri: auto-trim black border teruji unit, deteksi capture card (Elgato/AVerMedia/HDMI grabber) + hint auto-link di Properties; **WGC display/window/game, webcam/capture card HDMI, WASAPI mic/desktop/per-app belum terbukti di laptop** | AUDIT 1.0.4 PERSIS TERBUKTI (server) + HANYA LAPTOP-AKUN [T] |
| Browser source transparan via DLL engine, gain/mute per source | Browser source Edge headless re-render, audio WebAudio/media-element saja; **cross-origin media-element audio tetap beda**, audio per-source penuh belum setara | Inventaris #31 BEDA; AUDIT 1.0.3 Still different [T] |
| Media source format luas via engine + hardware decoding + clone transisi | Backend media MF compile terbukti; format di luar jalur MF/OpenH264 dan clone tanpa flicker di perangkat nyata [X] | Inventaris #32/#85 BEDA [T]; AUDIT 1.0.2 [T] |
| Audio expert lengkap: gate/comp expert/limiter/EQ/auto-gain/ducking/multitrack T1–T6/soundboard 12+custom/ReaStream | Pro-audio expert + ducking + multitrack MKV + loudness auto makeup (target −14 dB, clamp +18 dB, unit test) + soundboard 12 pad sintesis CC0 sendiri sudah terbukti server; **ReaStream UDP 58710 receiver native teruji parse/jitter/mixer, tetapi DAW asli + firewall + drift belum terbukti** (socket loopback diblokir sandbox EPERM, tes ignored beralasan) | AUDIT 1.0.2 + 1.0.4 [T] |
| Mobile: scrcpy terbundel, 5 popup HP, iPhone USB/AirPlay + Bonjour | scrcpy v5.2 terbundel + notice sejak 1.0.3; **5 popup HP belum persis**, AirPlay receiver GPL tidak dibundel (beda jujur), **mobile cast fisik Android/iPhone belum terbukti** | AUDIT 1.0.3 + 1.0.4 [T] |
| Virtual camera via worker/OBS string | MFCreateVirtualCamera Win11 sendiri; **muncul di Camera/Chrome/Zoom belum terbukti laptop** | Inventaris #80; AUDIT LAPTOP [T/X] |
| Plugin manifest `id/name/version/author/description/kind/entry` | Sudah kompatibel kunci yang sama (scanner `plugin.json`+`manifest.json`, sandbox tanpa `..`/`.dll`/`.exe`, contoh jam tulisan sendiri) | AUDIT 1.0.4 §12 [T] |

### 8.4 Performa

| Temuan referensi [T] | AdiStudio 1.0.4 | Bukti |
|---|---|---|
| Encoder hardware MediaSDK H.264/HEVC NVENC/AMF/QSV, saran 12–16 Mbps @1080p60, auto-adapt tangga penuh | MF hardware path jalur utama Windows **compile terbukti, realtime GPU nyata belum terbukti**; fallback OpenH264 software. Bench server debug 1,5-core: 720p30 5,3 fps, 1080p60 3,0 fps, RSS 45–62 MB — **bukan angka rilis/laptop**, tidak boleh diklaim sebagai performa produk | AUDIT 1.0.4 Pengukuran [T]; inventaris #75 BEDA besar |
| Memory guard pohon proses, Eco pause preview, Low Power/Game cap 10 FPS, diagnostics 20 sampel + 360 snapshot | Memory Guard sendiri dengan ambang tertulis (Reduced <1,5 GB bebas/<20%/>900 MB RSS; Eco <512 MB/<8%/>1,5 GB), Low Power cap 10 FPS, Eco pause, skala preview 1.0/0,66/0,4, budget cache 256/96/32 MB, policy unit-tested; **diagnostik tabel sampel/snapshot belum selengkap referensi**; RAM/CPU nyata idle/preview/LIVE di laptop kentang [X] | AUDIT 1.0.4 [T]; screenshot status guard Normal + AdiStudio 194 MB di Wine [T visual, bukan laptop] |
| Auto-adapt berdasarkan koneksi/drops | Auto-adapt nyata: drops naik >30 dalam 5 detik saat stream/record → turun satu tangga 1080p60→1080p30→720p60→720p30 + notice, teruji server; perilaku di jaringan nyata [X] | AUDIT 1.0.4 [T/X] |
| Installer kustom unsigned + CRT dinamis + PowerShell/reg.exe; update SHA256 sekanal | **AdiStudio unggul terbukti**: NSIS per-user 18.095.803 B, static CRT, update terverifikasi SHA256 sebelum installer dijalankan (mismatch ditolak), portable zip + SHA256SUMS + PROVENANCE, pola setup/portable isi sama; update end-to-end dari release publik [X laptop] | AUDIT 1.0.4 Build + Update [T] |
| Klaim ringan/VU 60 FPS/274+206 tes | Klaim referensi sendiri [X] statis; AdiStudio `cargo test` 68 passed 4 ignored [T AUDIT] — perbandingan jumlah tes tidak membuktikan kesetaraan fungsi | BINARY_AUDIT §9; AUDIT 1.0.4 [T] |

---

## 9. Yang tegas tidak terbukti (jangan dikarang)

Dari BINARY_AUDIT §11.6 + AUDIT 1.0.4, berlaku untuk kedua sisi:

- Referensi: format/suffix pipe & secret, port remote default, framing
  IPC, urutan spawn persis, jalur frame scrcpy/audio soundboard, isi
  marker `.studio-lite-install`, ambang memory guard, tabel preset
  lengkap, angka RAM/CPU nyata, layout/warna/default UI per kontrol,
  sisa field ObsProfile, lisensi build FFmpeg persis, perilaku runtime
  bridge/MediaSDK, fungsi di akun/perangkat nyata, klaim VirusTotal,
  VU 60 FPS persis, 274+206 tes, Dual Output di akun nyata.
- AdiStudio 1.0.4: semua verifikasi laptop/akun (install + RAM/CPU
  idle/preview/LIVE, MF hardware encode realtime, WGC/kamera/capture
  card, WASAPI, QR/login/chat/gift nyata, Manage Broadcast create room,
  LIVE Goal + update_room diterima akun, Boost/Wishes/multi-guest via
  panel Studio asli, dual LIVE + YouTube double, mobile cast fisik,
  virtual camera di app lain, browser source widget nyata, ReaStream
  DAW asli, update terverifikasi end-to-end, sesi panjang stabil).
- Kesetaraan visual piksel-per-dialog dan label Controls terpotong di
  resolusi laptop Ximena: [X] dari bahan ini.

Bar 100% **belum tercapai** untuk AdiStudio dan tidak boleh diklaim
atau dikabari sebagai 100% sebelum verifikasi laptop/akun di atas ada
(AUDIT.md, REFERENCE_INVENTORY.md, instruksi Ximena 2026-12-25).

## 10. Implikasi interoperabilitas (yang boleh dikejar clean-room)

1. Skema manifest plugin berkunci sama sudah diadopsi AdiStudio;
   pertahankan sandbox-nya.
2. Pola rilis setup + portable isi identik + SHA256SUMS sudah diadopsi;
   keunggulan AdiStudio (static CRT, hash-verified update, source +
   THIRD_PARTY_NOTICES terpublish, sesi terproteksi) jangan ditukar
   dengan kebiasaan buruk referensi (unsigned tanpa manifest, CRT
   dinamis, PowerShell/reg.exe, NOTICE URL diganti, path build bocor).
3. Area fungsi terberat referensi menurut ukuran modul bridge adalah
   scene, stream, feed/chat, auth — prioritas backlog AdiStudio tetap
   di situ, dengan bukti akun nyata sebagai penentu, bukan string.
4. Yang tidak dikejar: menyalin bridge JS/protokol MediaSDK/aset
   soundboard/teks tutorial/ikon mereka, mengunduh-menjalankan
   MediaSDK TikTok headless meniru mereka, dan mengarang fungsi
   platform tanpa endpoint lawful terverifikasi (Boost purchase,
   Wishes gift-bar resmi, multi-guest invite, metadata mid-live penuh)
   — tampilkan handoff resmi/jujur, bukan dummy.
