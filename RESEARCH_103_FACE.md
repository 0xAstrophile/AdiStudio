# RESEARCH_103 — Face AR ML terkecil yang lawful dibundel (YuNet + tract)

Tanggal: 2026-12-25. Riset saja; tidak ada kode AdiStudio yang diubah oleh
riset ini. Model hanya diunduh ke `/tmp/face103/` (tidak masuk repo).
Spike Rust ada di luar repo AdiStudio
(`~/workspace/agents/9b3b23aa-ad07-4d9b-b0d8-d54b36d25bc7/face103-spike/`).

Konteks: `RESEARCH_102.md` §5 (rustface vs YuNet+tract vs MediaPipe) dan
`AUDIT.md` 1.0.2 Face AR (detektor klasik YCbCr saat ini, akurasi di bawah
ML, frontal + cahaya bagus). Batasan Ximena tetap: unofficial boleh asal
bukan ilegal, akun sendiri, tanpa bypass eligibility/paywall, session tidak
ke pihak ketiga, lisensi dicek, GPL/AGPL tidak disalin ke MIT/Apache.
Face AR ini murni lokal di frame kamera user sendiri; tidak menyentuh
session/platform sama sekali.

## Rekomendasi final (konkret)

**YuNet `face_detection_yunet_2026may.onnx` (MIT, 229.738 byte) +
crate `tract = { version = "=0.23.12", default-features = false,
features = ["onnx"] }` (MIT OR Apache-2.0), model di-`include_bytes!`.**

Alasan memilih varian 2026may, bukan 2023mar yang disebut RESEARCH_102:
2023mar input-nya fixed `[1,3,640,640]`; di ONNX Runtime maupun tract
shape itu tidak bisa ditimpa ke 320 (tract: `Failed analyse for node #112
"Conv_0" ConvHir`; ORT: `INVALID_ARGUMENT ... Got: 320 Expected: 640`).
OpenCV DNN yang selama ini me-reshape diam-diam. 2026may adalah re-export
bobot yang sama dengan dim H/W simbolik (README folder model OpenCV Zoo),
jadi bisa jalan 320×192 — 4× lebih sedikit piksel daripada 640×640.
Terbukti di spike: 2023mar@640 = 125,9 ms vs 2026may@320×192 = 13,6 ms
(server ini, CPU terbatas 1,5 core bersama).

### Preprocessing

- Letterbox frame sumber ke `W=320`, `H=round32(320*src_h/src_w)`
  di-clamp 160..=320 (kamera 16:9 → 320×192; portrait 9:16 → 192×320
  atau 320×320). W/H harus kelipatan 32 (stride terbesar).
- Resize bilinear (crate `image` Triangle sudah ada di AdiStudio),
  pad abu 114, simpan `scale, pad_x, pad_y` untuk mapping balik.
- Tensor f32 NCHW `[1,3,H,W]`, channel **BGR**, nilai mentah 0–255,
  **tanpa normalisasi** (konvensi OpenCV `FaceDetectorYN`/blobFromImage
  scale 1.0). Uji RGB pada potret B/W memberi hasil nyaris sama
  (skor 0,908 vs 0,912) tapi BGR adalah konvensi training/OpenCV; pakai BGR.
- `set_input_fact(0, "1,3,{H},{W},f32")` lalu `into_model()` +
  `into_runnable()`; cache `Runnable` per (W,H) — prepare terukur
  122–271 ms sekali, jangan per frame.
- Jalankan deteksi tiap 2–3 frame (±10–15 Hz), smoothing EMA pada
  box+landmark untuk AR; render tetap per frame dari hasil terakhir.

### Postprocessing (decode sendiri dari fakta format, bukan salinan kode)

Output 12 tensor, urutan: `cls_8, cls_16, cls_32, obj_8, obj_16, obj_32,
bbox_8, bbox_16, bbox_32, kps_8, kps_16, kps_32`, masing-masing
`[1, (H/s)*(W/s), C]` untuk stride s ∈ {8,16,32}, C = 1/1/4/10.
Graf sudah berisi Sigmoid untuk cls/obj (6 node Sigmoid), jadi:

```
score = sqrt(cls * obj)              // JANGAN sigmoid lagi
cx = (bbox[0] + gx) * s ; cy = (bbox[1] + gy) * s
w  = exp(bbox[2]) * s   ; h  = exp(bbox[3]) * s
kps[k] = ((kps[2k] + gx) * s, (kps[2k+1] + gy) * s)   // k=0..4
```
`gx,gy` = kolom/baris sel (idx % (W/s), idx / (W/s)). Lalu mapping
letterbox balik: `(v - pad) / scale`, normalisasi 0..1 seperti `FaceBox`
sekarang. Landmark berurutan: mata kanan, mata kiri, ujung hidung,
sudut mulut kanan, sudut mulut kiri (demo OpenCV Zoo). Dari situ:
`eye_y` = rata-rata y kedua mata relatif box; kacamata bisa diputar
mengikuti garis mata (atan2) — peningkatan nyata dari eye-band klasik.

- Threshold: conf ≥ 0,85 untuk masuk (demo OpenCV default 0,9;
  `yunet.py` 0,6). Untuk tracking AR pakai hysteresis sederhana:
  terima ≥0,85, pertahankan selama ≥0,6.
- Sortir skor menurun, topK 5000, NMS IoU ≥ 0,3 dibuang (default OpenCV).
- Ambil wajah skor tertinggi (atau terbesar) untuk Face AR satu wajah.

## Model: lisensi persis, URL resmi, ukuran, hash

Folder `models/face_detection_yunet` di OpenCV Zoo: README menyatakan
"All files in this directory are licensed under MIT License"; file
`LICENSE` persisnya:

> MIT License — Copyright (c) 2020 Shiqi Yu <shiqi.yu@gmail.com>
> (teks MIT standar; salinan terunduh 1.085 byte,
> SHA256 `c83b8120c50ccbd4c4f96edf53141bdd566ebb8f8e9227e415326aa1b1aba958`)

Kewajiban bundling: sertakan copyright + teks MIT itu di
`THIRD_PARTY_NOTICES.md` (dan/atau file LICENSE model di installer).
MIT kompatibel dibundel ke AdiStudio MIT OR Apache-2.0. Bukan Apache-2.0
(itu SFace di folder sebelah — sumber sekunder sering tertukar).

URL resmi (raw LFS; jangan ambil pointer LFS 131 byte dari git tree):

- https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2026may.onnx
- https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx
- LICENSE: https://raw.githubusercontent.com/opencv/opencv_zoo/main/models/face_detection_yunet/LICENSE

Terukur di `/tmp/face103/` (unduh 2026-12-25):

| File | Byte | SHA256 |
|---|---:|---|
| face_detection_yunet_2026may.onnx | 229.738 | `ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0` |
| face_detection_yunet_2023mar.onnx | 232.589 | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| face_detection_yunet_2023mar_int8.onnx | 100.416 | `321aa5a6afabf7ecc46a3d06bfab2b579dc96eb5c3be7edd365fa04502ad9294` |
| face_detection_yunet_2023mar_int8bq.onnx | 122.489 | `49f000ec501fef24739071fc7e68267d32209045b6822c0c72dce1da25726f10` |

SHA256 2023mar cocok dengan oid LFS upstream. Graf: IR 6, opset 11,
106 node (53 Conv, 15 Relu, 4 MaxPool, 2 Resize, 2 Add, 12 Transpose,
12 Reshape, 6 Sigmoid), 53.121 parameter. Akurasi upstream (README,
WIDER Face val): AP easy 0,8844 / medium 0,8656 / hard 0,7503;
wajah terdeteksi ±10×10 s/d 300×300 px pada ukuran input.
Varian int8 tidak direkomendasikan: graf QLinearConv opset 13 +
domain Microsoft; di ORT 1.32 int8 jalan tapi 357,6 ms @640 (lebih
lambat dari fp32 di CPU ini), int8bq gagal di ORT
(`DequantizeLinear ... block_size`), dan dukungan tract untuk
QLinear* belum terverifikasi. Hemat 129 KB tidak sebanding risikonya.

## Runtime Rust: tract vs ort vs wonnx

| | tract 0.23.12 | ort 2.0.0-rc.15 | wonnx 0.5.1 |
|---|---|---|---|
| Lisensi crate | MIT OR Apache-2.0 | MIT OR Apache-2.0 (native ONNX Runtime MIT, © Microsoft) | MIT OR Apache-2.0 |
| Jenis | Pure Rust, CPU | Binding C++ ONNX Runtime, DLL native terpisah/static | Pure Rust di atas wgpu (GPU) |
| Rilis | 2026-12-18, aktif (Sonos) | 2026-10-19, masih **rc**, belum ada 2.0 stabil; pin persis | 2023-09-30, **stale ±3 tahun**, wgpu 0.16 |
| Ukuran | Spike standalone **22.251.616 byte** (Linux x64, strip, thin-LTO, panic=abort, termasuk `image` jpeg/png + std; gzip 7.537.403) | `onnxruntime.dll` Windows x64 ±11–15 MB (Mozilla: 10,87 MB @1.26 → 14,7 MB @1.32) di luar exe | wgpu stack besar; belum diukur, pasti multi-MB |
| Syarat jalan | CPU saja, Windows/Linux/macOS | DLL harus ikut installer; download-binaries saat build (supply-chain) | Vulkan/DX12/Metal wajib — berisiko di laptop kentang |
| YuNet terbukti? | **Ya, spike ini** (lihat bukti) | Ya via ORT Python 1.32 (mesin sama) | Tidak diuji; operator coverage terbatas |

Catatan tract penting:
- Crate facade resmi adalah `tract`, bukan `tract-onnx` (internal,
  tidak stabil — kata README upstream sendiri).
- **Default features tract berat**: `cuda-13000, metal, flate2, onnx,
  profile, pulse, transformers`. Wajib `default-features = false,
  features = ["onnx"]` seperti spike. MSRV tract 0.23 = Rust 1.91.
- Bobot binary adalah biaya nyata: spike tract+image 22,25 MB vs
  AdiStudio.exe Windows saat ini 13.441.536 byte dan installer
  4.912.022 byte. Delta persis ke exe Windows **belum terukur**
  (spike Linux, termasuk std+image yang sudah ada di AdiStudio);
  integrasi harus mengukur exe+installer sebelum/after dan
  melaporkannya. Perkiraan jujur: installer naik beberapa MB.
  RAM proses spike total (maxrss anak) 28.728 KB — kecil.
- Build tract dari nol di server ini 22m27s (CPU bersama terbatas);
  CI/release harus cache target dir.

Alternatif terkecil secara teori: forward YuNet tulis tangan
(grafnya cuma Conv/Relu/MaxPool/Resize/Add/Sigmoid; bobot MIT dibaca
dari ONNX) bisa <100 KB kode + 230 KB model, tanpa runtime. Itu jalur
fase-2 bila kenaikan installer tract tidak diterima; risiko bug
implementasi + waktu verifikasi numerik membuatnya bukan pilihan
untuk rilis sekarang. Jangan menyalin implementasi orang lain yang
GPL/AGPL untuk itu — tulis dari fakta arsitektur/graf.

## Alternatif rustface (SeetaFace)

- Crate `rustface` 0.2.0 (2026-12-23; sebelumnya 0.1.7 tahun 2021),
  **BSD-2-Clause**, pure Rust, dep normal hanya `rayon`. Model
  `seeta_fd_frontal_v1.0.bin` **1.209.904 byte** di repo
  atomashpolskiy/rustface — 5× lebih besar dari YuNet, dan lisensi
  model mengikuti BSD-2 SeetaFace (© 2016 VIPL group, CAS).
- Kelebihan: tanpa runtime ML, delta binary ≈ model 1,21 MB + kode
  kecil + rayon. Kekurangan: **tanpa landmark** (box+skor saja),
  cascade frontal lama, wajah <40×40 px tidak terdeteksi (README),
  akurasi di bawah YuNet (AP WIDER 0,88/0,87/0,75) dan belum ada
  angka akurasi rustface yang terverifikasi di riset ini.
- Kesimpulan: rustface menang hanya bila ukuran installer adalah
  satu-satunya kriteria. Untuk Face AR (kacamata/stiker mengikuti
  mata), landmark YuNet adalah pembeda fungsional; selisih model
  justru memihak YuNet, selisih runtime memihak rustface.

MediaPipe/BlazeFace tetap tidak direkomendasikan (RESEARCH_102):
Apache-2.0 lawful tapi runtime TFLite/LiteRT C++ terberat untuk Rust.

## Bukti tes (server ini, 2026-12-25)

Gambar: (a) potret public domain Emma Albani 1899, 600×862,
Wikimedia Commons `File:EmmaAlbani1899.jpg` (PD-Australia/PD-US),
SHA256 `699117dcdaffa05f7c180871867ffc206d5a1f4b7ea1e6b742782eb225c8e058`;
(b) `largest_selfie.jpg` 2048×1150 dari folder model OpenCV Zoo (MIT);
(c) sintetis oval+ mata ala unit test AdiStudio 320×320.

tract 0.23.12 spike (BGR, letterbox pad 114; skor spike memakai
sigmoid ganda sehingga terbaca 0,7136 — skor benar sqrt(cls·obj)
= 0,9123 dari output yang sama, terverifikasi ORT):

- 2026may @320×320 potret: prepare 270,6 ms, infer **20,28 ms**
  rata-rata n=50, 1 wajah setelah NMS IoU 0,3:
  box (240,8, 118,3, 89,9, 120,3) px, norm (0,401, 0,137, 0,150, 0,140);
  landmark mata (255,8,163,4) (288,1,164,3), hidung (261,1,184,3),
  mulut (257,3,206,5) (284,2,205,5).
- 2026may @320×192 largest_selfie: infer **13,62 ms**, 33 wajah
  setelah NMS; teratas box (1139,9, 879,8, 128,9, 161,8),
  landmark (1173,8,943,2) (1227,8,941,1) (1200,5,974,4)
  (1183,2,1012,0) (1226,9,997,7).
- Sintetis oval: 0 wajah (skor maks 0,1249 versi benar) — benar
  menolak, beda dengan detektor klasik yang menerimanya; unit test
  sintetis lama harus diganti fixture foto bebas-lisensi kecil atau
  test decode tensor buatan.
- 2023mar @640×640 potret: infer 125,86 ms, box (240,3,119,2,88,3,117,1)
  — konsisten dengan 2026may@320. 2023mar @320 gagal analyse di tract.
- Cross-check ONNX Runtime 1.32.0 (Python, CPU): hasil box/landmark
  sama <0,1 px; skor benar 0,9123 @320 dan 0,9294 @640; infer ORT
  20,4 ms @320×320, 14,1 ms @320×192, 84,1 ms @640 (mesin sama,
  angka absolut tidak mewakili laptop user).
- Resolusi terlalu kecil menurunkan skor: potret @256 skor maks
  0,8935, @192 0,7986 — jangan turun di bawah 320 sisi panjang.

## Batas / yang belum terverifikasi

- Delta ukuran exe Windows + installer setelah tract masuk: belum
  diukur (wajib diukur saat integrasi; spike Linux 22,25 MB bukan delta).
- Timing/RAM di laptop kentang Ximena: belum; angka server hanya
  pembanding relatif antar-varian. Targetkan deteksi 10–15 Hz +
  smoothing agar aman.
- Akurasi pada kamera user (cahaya, sudut, masker, banyak wajah):
  belum; angka AP adalah WIDER Face upstream.
- tract di Windows MSVC: belum dibuild di spike ini (Linux saja);
  upstream menyatakan Windows didukung, tapi buktikan saat integrasi.
- Model 2026may lebih baru dari RESEARCH_102; hash di atas adalah
  yang terunduh hari ini — pin hash itu di repo saat membundel dan
  verifikasi ulang bila upstream berubah.
- Satu approval exec sempat timeout di tengah riset; perintahnya
  tetap selesai dan hasilnya dipakai di atas, tidak ada yang perlu
  diulang/di-approve ulang untuk laporan ini.

## Checklist integrasi (untuk fase implementasi, bukan riset ini)

1. `tract = { version = "=0.23.12", default-features = false, features = ["onnx"] }`
2. Bundel `face_detection_yunet_2026may.onnx` (229.738 B, SHA256 di
   atas) via `include_bytes!`; tambah notice MIT YuNet © Shiqi Yu +
   MIT/Apache tract ke `THIRD_PARTY_NOTICES.md`.
3. Letterbox 320×(kelipatan 32), BGR 0–255, cache Runnable per ukuran,
   deteksi tiap 2–3 frame, conf 0,85/0,6 hysteresis, NMS IoU 0,3.
4. `FaceBox` + landmark 5 titik + sudut mata; fallback detektor
   klasik bila model gagal load (jangan crash, jujur di UI).
5. Ukur exe/installer/RAM sebelum-after di Windows; ganti unit test
   sintetis dengan fixture decode/foto PD; uji di laptop Ximena.

Sumber utama: folder model OpenCV Zoo (README/LICENSE/demo di repo
opencv/opencv_zoo), crates.io metadata tract/ort/wonnx/rustface
(2026-12-25), README sonos/tract, atomashpolskiy/rustface,
Mozilla Bugzilla 2039862/2094454 (ukuran onnxruntime.dll),
Wikimedia Commons File:EmmaAlbani1899.jpg.
