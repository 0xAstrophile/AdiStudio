# AdiStudio — Research 1.0.4: riset ulang EKSTRA mendalam 6 beda

Tanggal: 25 Desember 2026 (WIB). Pemicu: Ximena menantang apakah benar sudah
dicari referensi GitHub/manapun untuk membuat 6 fitur beda sama persis.
Metode: baca RESEARCH_102.md + RESEARCH_103_PLATFORM_SCRCPY.md + AUDIT.md
dulu, lalu GitHub code search + repo search jauh lebih luas (istilah
endpoint, nama fitur, bahasa Indonesia/China/Spanyol/Vietnam) + web search,
lisensi kandidat dicek dari file LICENSE langsung. Query persis dan repo
yang diperiksa dicatat per target di bawah (ringkasan; daftar query lengkap
ada di laporan riset anak yang menjadi dasar file ini).
Batasan: unofficial boleh asal bukan ilegal; akun sendiri; tanpa bypass
eligibility/paywall; session tidak ke pihak ketiga; bahan hanya lisensi
bersih; kode dekompilasi proprietary dan AGPL tidak disalin.

## Ringkasan: 3 kesimpulan lama TERBALIK/berubah

| # | Target | Kesimpulan 102/103 | Kesimpulan 104 |
|---|---|---|---|
| 1 | Boost purchase native | tetap beda | **tetap beda** (handoff web resmi + baru: trigger panel Promote LIVE Studio via Stream Deck lokal MIT) |
| 2 | Viewer Wishes gift bar resmi | tetap beda | **tetap beda native**; TAPI tetangganya **LIVE Goal resmi bisa publish/start/pin** (implementasi MIT, session lokal) + trigger panel Viewer Wishes via Stream Deck lokal |
| 3 | Signing clean-room | signer MIT = cadangan | **tidak ada signer MIT yang benar-benar clean-room**; semua port deobfuscation/tracing webmssdk; msToken server-issued tidak bisa dihitung lokal |
| 4 | Multi-guest invite | tetap beda | native **tetap beda**; baru: handoff lokal membuka panel co-host/multi-guest LIVE Studio via Stream Deck localhost (MIT, parameterless) |
| 5 | Metadata mid-live | 0 hasil, tetap beda | **kandidat konkret baru**: `POST webcast/room/update_room/` (streamerz MIT, judul saja), belum terverifikasi live oleh penulisnya |
| 6 | ReaStream receiver native | beda permanen, format tak terdokumentasi | **TERBALIK: bisa ditutup lawful.** Format terdokumentasi publik (spec 1014.org Justin Frankel/Cockos), receiver Rust MIT-OR-Apache terverifikasi bit-exact lawan REAPER asli |

---

## 1. Boost/Promote purchase in-app desktop — tetap beda

Query code (sebagian): `"promote/order" tiktok`, `"live_promote" tiktok`,
`"boost_live" tiktok`, `"promote_balance" tiktok` (0),
`"promote/prepare" tiktok` (0), `"promote/delivery" tiktok` (0),
`"live_promote_order"` (0), `promosi live tiktok boost koin`,
`TikTok 直播推广 订单 金币` (0). Repo search: `tiktok promote live boost
api` (0), `tiktok boost live` (16, bot/fake-boost). Web id/zh juga.

Repo diperiksa: maithaihuy16102004/VideoVault (tanpa LICENSE; hanya
handoff URL promote/web/delivery untuk video), 1qz2kt/ads-knowledge-public
(tanpa LICENSE root; dokumen), dannguyen9x/tiktok-live-studio-mcp (**MIT**;
action `com.tiktok.livestudio.promote` via Stream Deck Socket.IO localhost
ke LIVE Studio resmi, session tetap di app resmi), juanhernandez17/
TikTok-Booster (GPL-3.0, fake engagement, ditolak),
akitaonrails/tiktok_analysis (dekompilasi proprietary, ditolak),
TikTool/TikUltra/EulerStream (berbayar, session ke pihak ketiga, ditolak;
tidak menjual Promote purchase).

Kesimpulan: tidak ada kontrak purchase publik. Lawful: handoff Promote web
resmi (18+/1.000 followers + pembayaran di TikTok) atau trigger panel
Promote LIVE Studio lokal. Native purchase **tetap beda**.

## 2. Viewer Wishes gift bar — tetap beda native; LIVE Goal bisa

Query code (sebagian): `"viewer_picks" tiktok` (38), `"ViewerPicksInfo"`
(74), `"viewerWishes" tiktok` (37), `"gift_bar" tiktok live` (23),
`"viewer_picks/create" OR "viewer_picks/start"` (**0**),
`keinginan penonton tiktok live gift wishes` (noise),
`观众心愿 直播 礼物 TikTok` (0), `"webcast/goal/commit"` (5),
`"webcast/goal/pin"` (5). Repo search viewer wishes/live goal = 0.

Repo diperiksa: **HadesVks/Projecto-9x (MIT, LICENSE dibaca)** —
implementasi bekerja-di-kode LIVE Goal resmi: `webcast/goal/commit/`
(status=2 aktif/4 cancel, maks 3 subgoal), `webcast/goal/pin/`,
`webcast/goal/get/`; unit test payload + komentar lapangan soal penolakan
server `status_code=10014`; cookies akun sendiri lokal, tidak ada
X-Bogus/X-Gnarly/msToken/sign-server terdeteksi. Caveat: konteks repo
multi-akun/stealth — yang diambil hanya fakta endpoint/payload.
dannguyen9x/tiktok-live-studio-mcp (MIT; action viewerwishes + livegoal
lokal). tonygeb23/access-for-tiktok (MIT; peta UI). zerodytrash/
TikTok-Live-Connector (**AGPL-3.0** + Euler sign server, ditolak).
isaackogan proto (**AGPL-3.0**, ditolak salin). PirateTok (0BSD, event
read-only). hayzeed referensi (GPL, overlay lokal). akitaonrails
(dekompilasi, ditolak; membuktikan varian `goal/commit_v2` mobile).

Kesimpulan: start/stop gift bar Viewer Wishes resmi dari AdiStudio native
**tetap beda** (read-only event + overlay lokal + trigger panel resmi).
**LIVE Goal resmi publish/start/pin berpotensi bisa ditutup** — wajib
verifikasi akun/region sendiri, risiko ToS dinyatakan.

## 3. Signing clean-room — tidak ada yang benar-benar clean-room

Query repo: `tiktok X-Bogus signer`, `tiktok msToken signer` (0),
`抖音 X-Bogus 签名`, `tiktok signature clean room`, `X-Gnarly from
scratch` (0), bahasa id/vi/es/pt (0). Code: `"X-Gnarly" "webmssdk"` (238),
`"x-gnarly" "5.3.2"` (49), `"generate_x_gnarly"` (7), dll.

Repo diperiksa: justscrapeme (MIT tapi repo "Reverse Engineering";
README klaim 5.3.3, `encode.js` masih 5.1.0 — klaim ≠ bekerja),
3MH-Technologies/tiktok-internals (MIT, label clean-room tapi README
sendiri: dynamic tracing bundle resmi — bukan clean-room berdinding),
sangzun-han/Tiktok-Api (MIT, konstanta "Taken from webmssdk"),
DudeGeorgesTG (tanpa LICENSE, deobfuscation), carcabot/haig233 (MIT,
reverse-engineering 5.1.3), Evil0ctal + Johnserf-Seed/f2 (Apache-2.0;
f2 membuktikan msToken asli server-issued, yang false = fabrikasi),
RemakeLive/tiktok-signer (menjalankan bundle webmssdk proprietary lokal —
bekerja tapi bukan clean-room, bundle tak boleh didistribusikan),
JoeanAmier/RUSOCIAL (GPL-3.0), spleenish/Switch3301 (tanpa lisensi,
decompiler).

Kesimpulan: di bawah batasan "tanpa menyalin port deobfuscation" tidak ada
bahan signer yang lolos. msToken tidak bisa dihitung lokal. Lawful:
read-path tanpa signer (PirateTok 0BSD), endpoint unsigned yang teruji
per-endpoint, signing oleh script TikTok di browser/sesi user sendiri.
Signer pihak ketiga tetap ditolak.

## 4. Multi-guest/co-host invite — native tetap beda, handoff lokal baru

Query repo: `tiktok live cohost`, `tiktok linkmic` (0),
`抖音 连麦 直播 接口` (0), `tiktok live studio stream deck` (7).
Code: `"linkmic_multi_guest"` (67, semua dekompilasi), `"linkmic_permit"`
(1, dekompilasi), `"permit_linkmic"` (0), `"cohost/invite" webcast` (0),
`"multi_guest/permit"` (0), `"stream_deck/action_emit"` (7).

Repo diperiksa: akitaonrails + cxxsheng (dekompilasi tanpa LICENSE,
ditolak, tidak dibaca lebih jauh), Coffee-Boyy/TikTok-Scorekeeper (tanpa
LICENSE, read-only roster), isaackogan (AGPL, event saja), TikUltra MCP
(pihak ketiga, ditolak), **dannguyen9x/tiktok-live-studio-mcp (MIT)** —
kontrol LIVE Studio resmi via Stream Deck Socket.IO localhost, action
parameterless `co-host`/`multi-guest`, terverifikasi Studio 1.33.2,
eligibility ditolak Studio dengan code -1.

Kesimpulan: invite/permit/kick/RTC native **tetap beda**. Handoff lokal
membuka panel co-host/multi-guest di LIVE Studio resmi bisa lawful;
memilih guest tetap di Studio.

## 5. Metadata mid-live — kandidat baru belum terverifikasi

Query code: `"webcast/room/update"` (16), `"webcast/room/modify"` (1
dekompilasi), `"room/update_title"` (0), `"webcast/room/update_room"`
(**6**), bahasa zh/es/id/vi. Web es: tidak ada cara publik resmi.

Repo diperiksa: **PedroZamecki/streamerz (MIT)** — `set_stream_title`
POST JSON {title, room_id} ke `webcast.tiktok.com/webcast/room/
update_room/` lewat ekstensi browser user sendiri (script TikTok yang
signing, session lokal); docs-nya sendiri: live acceptance ditunda,
belum terverifikasi broadcast nyata. vxnez/AFK-LiveDesk (MIT; ladder 4
shape tebakan room/update + update_info, komentar sendiri mengakui tidak
ada endpoint terdokumentasi, tanpa bukti sukses). Loukious (tanpa LICENSE,
RapidAPI signer pihak ketiga, ditolak). PirateTok tetap create/info saja.

Kesimpulan: uji `update_room` (judul saja) di akun sendiri saat LIVE
sendiri; sukses = target tertutup, ditolak = kesimpulan lama berlaku.
Sampai uji itu, jangan klaim bisa.

## 6. ReaStream receiver native — BISA ditutup lawful (revisi 102)

Query repo: `reastream` (19), `reastream protocol` (2), `reastream udp`
(6), `libReaStream`, `topic:reastream`, dll. Code: `"MRSR" reastream`
(20), `reastream wireshark` (5), per bahasa rust/python/go/c++/java/
kotlin/dart/typescript/lua. Web: port/spec/1014.org/forum Cockos/
Wireshark dissector/OBS plugin.

Format terdokumentasi: **UDP 58710**, little-endian. Audio: magic `MRSR`,
u32 size, identifier 32B NUL-padded (default `default`), u8 channels,
u32 sample rate, u16 sblocklen maks 1200, sample f32 planar; header 47B.
MIDI: magic `mRSR` + event VST-MIDI. Tanpa sequence/timestamp/FEC.
Spec `reastream.txt` identik di 4 repo, diatribusikan ke
1014.org (situs Justin Frankel, pendiri Cockos).

Repo bersih yang bekerja: **tluijken/scythe (MIT OR Apache-2.0, Rust)** —
send+receive audio+MIDI, verifikasi bit-exact dua arah lawan REAPER asli;
niusounds/dart_reastream (MIT), niusounds/libReaStream (Apache-2.0),
xveiga/DawCord (MIT, audio), AxxlForce (MIT, audio),
WolfganP/reastream-wireshark (public domain/BSD-3 dissector),
JessyJP (GPL-3.0 MATLAB). Tanpa lisensi (jangan salin, bukti saja):
JonBons/ReaStreamListen, ViniciusCostaGrillo, gyfooya, qiandaji.
False friend: troyotasupra/Tstream (AGPL, protokol sendiri),
Metaloul/Dawsend (MIT, protokol sendiri). OBS: tidak ada plugin native,
semua host VST Cockos.

Kesimpulan: receiver native lawful dari referensi berlisensi + notice,
nama ReaStream nominatif saja, binary Cockos tetap tidak dibundel.
Bukti laptop tetap perlu: DAW asli, firewall 58710, jitter/drift.

---

## Tindak lanjut implementasi 1.0.4

Diimplementasikan dari temuan lawful di atas: (a) ReaStream receiver
native UDP 58710; (b) LIVE Goal resmi goal/commit|pin|get; (c) update
judul mid-live via room/update_room dengan error jujur; (d) handoff panel
LIVE Studio via Stream Deck localhost (promote/viewerwishes/co-host/
multi-guest/livegoal). Signing tetap tanpa signer deobfuscation.
Boost native, Viewer Wishes native, multi-guest native tetap beda dan
dinyatakan apa adanya. Bar 100% tidak diklaim.
