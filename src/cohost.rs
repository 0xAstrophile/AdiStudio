//! AI Co-host ("Jarvis"): free template brain + optional user Gemini
//! key. Clean-room: behaviour modelled on the reference feature list
//! (reply mentioning viewer name, gift > comment > new viewer > idle
//! talk, spam/profanity filter, risky names masked as "kak", gift
//! HUD animation, personas Penyayang/Penjilat/Sarjana/Peramal).
//! No API key required; template brain runs fully offline.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Persona {
    Jarvis,
    Penyayang,
    Penjilat,
    Sarjana,
    Peramal,
}
impl Persona {
    pub fn label(self) -> &'static str {
        match self {
            Persona::Jarvis => "Jarvis (kasual, percaya diri, suka bercanda)",
            Persona::Penyayang => "Penyayang",
            Persona::Penjilat => "Penjilat",
            Persona::Sarjana => "Sarjana",
            Persona::Peramal => "Peramal (!khodam / !zodiak setelah gift)",
        }
    }
    pub fn from_str(s: &str) -> Persona {
        match s {
            "penyayang" => Persona::Penyayang,
            "penjilat" => Persona::Penjilat,
            "sarjana" => Persona::Sarjana,
            "peramal" => Persona::Peramal,
            _ => Persona::Jarvis,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Persona::Jarvis => "jarvis",
            Persona::Penyayang => "penyayang",
            Persona::Penjilat => "penjilat",
            Persona::Sarjana => "sarjana",
            Persona::Peramal => "peramal",
        }
    }
    fn tone(self) -> &'static str {
        match self {
            Persona::Jarvis => "kasual, percaya diri, suka bercanda ringan",
            Persona::Penyayang => "lembut, perhatian, menyemangati",
            Persona::Penjilat => "memuji penonton habis-habisan tapi tetap sopan",
            Persona::Sarjana => "pintar, suka fakta singkat, tetap santai",
            Persona::Peramal => "mistis jenaka, ramalan hiburan saja",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Priority {
    Idle = 0,
    NewViewer = 1,
    Comment = 2,
    Gift = 3,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub user: String,
    pub text: String,
    pub priority: Priority,
    pub gift_name: String,
}

const PROFANITY: &[&str] = &[
    "anjing", "bangsat", "kontol", "memek", "ngentot", "jancok", "asu", "bajingan",
    "tolol", "goblok", "idiot", "bego", "kampret", "sialan", "fuck", "shit", "bitch",
    "porno", "bokep", "judi", "slot gacor", "togel", "pinjol",
];
const SENSITIVE: &[&str] = &[
    "politik", "presiden", "pemilu", "partai", "agama", "tuhan", "nabi", "suku",
    "ras ", "kafir", "sesat",
];

pub fn contains_bad(text: &str, extra_banned: &str) -> bool {
    let t = text.to_ascii_lowercase();
    PROFANITY.iter().any(|w| t.contains(w))
        || extra_banned
            .split(',')
            .map(|w| w.trim().to_ascii_lowercase())
            .filter(|w| w.len() >= 3)
            .any(|w| t.contains(&w))
}

/// Risky display names (profanity, links, phone-like, all symbols)
/// are masked as "kak" before being spoken/shown.
pub fn safe_name(user: &str) -> String {
    let u = user.trim().trim_start_matches('@');
    let lower = u.to_ascii_lowercase();
    let digits = u.chars().filter(|c| c.is_ascii_digit()).count();
    if u.is_empty()
        || u.chars().count() > 24
        || PROFANITY.iter().any(|w| lower.contains(w))
        || lower.contains("http")
        || lower.contains(".com")
        || lower.contains("www")
        || digits >= 8
        || !u.chars().any(|c| c.is_alphabetic())
    {
        return "kak".into();
    }
    // Speakable: keep letters/digits/space/underscore/dot, collapse.
    let clean: String = u
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '_' || c == '.' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        "kak".into()
    } else {
        clean
    }
}

fn pick<'a>(options: &[&'a str], seed: u64) -> &'a str {
    options[(seed as usize) % options.len()]
}
fn seed_of(s: &str) -> u64 {
    s.bytes().fold(1469598103934665603u64, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    })
}

pub struct Brain {
    pub persona: Persona,
    pub name: String,
    pub topic: String,
    pub banned: String,
    seen_users: HashSet<String>,
    counter: u64,
}
impl Brain {
    pub fn new(persona: Persona, name: &str, topic: &str, banned: &str) -> Self {
        Self {
            persona,
            name: if name.trim().is_empty() {
                "Jarvis".into()
            } else {
                name.trim().into()
            },
            topic: topic.trim().into(),
            banned: banned.into(),
            seen_users: HashSet::new(),
            counter: 0,
        }
    }
    fn style_wrap(&self, core: String, seed: u64) -> String {
        match self.persona {
            Persona::Penyayang => format!("{core} Semangat terus ya, kamu hebat."),
            Persona::Penjilat => format!(
                "{core} {}",
                pick(
                    &[
                        "Kamu memang penonton terbaik di sini, serius.",
                        "Selera kamu kelas satu, tidak ada lawan.",
                        "Host beruntung banget punya penonton kayak kamu."
                    ],
                    seed
                )
            ),
            Persona::Sarjana => format!(
                "{core} {}",
                pick(
                    &[
                        "Fakta singkat: otak manusia menghasilkan listrik cukup buat menyalakan lampu kecil.",
                        "Fakta singkat: madu tidak pernah basi, arkeolog menemukan madu ribuan tahun yang masih layak makan.",
                        "Fakta singkat: gurita punya tiga jantung."
                    ],
                    seed
                )
            ),
            _ => core,
        }
    }
    /// Template reply, 1-2 sentences, mentions the viewer.
    /// Returns None when the comment must be ignored (spam/bad).
    pub fn reply(&mut self, ev: &Event) -> Option<String> {
        self.counter += 1;
        let seed = seed_of(&ev.user) ^ seed_of(&ev.text) ^ self.counter.wrapping_mul(2654435761);
        let who = safe_name(&ev.user);
        let returning = !self.seen_users.insert(ev.user.to_ascii_lowercase());
        let text = ev.text.trim();
        let lower = text.to_ascii_lowercase();
        if ev.priority == Priority::Gift {
            let gift = if ev.gift_name.trim().is_empty() {
                "gift-nya".to_string()
            } else {
                format!("gift {}", ev.gift_name.trim())
            };
            let core = format!(
                "{}",
                pick(
                    &[
                        &format!("Wah, makasih banyak {who} buat {gift}! Kamu bikin LIVE ini makin seru."),
                        &format!("{who}, {gift} diterima dengan hormat. Terima kasih sudah support host!"),
                        &format!("Gila sih {who}, makasih {gift}-nya. Semoga rezekimu lancar terus."),
                    ],
                    seed
                )
            );
            let core = if self.persona == Persona::Peramal {
                format!("{core} Sekarang kamu boleh minta !khodam atau !zodiak, tulis saja di komentar.")
            } else {
                core
            };
            return Some(self.style_wrap(core, seed));
        }
        if ev.priority == Priority::NewViewer {
            let core = if returning {
                format!("Eh {who} balik lagi, senang lihat kamu. Duduk yang nyaman, LIVE-nya lagi jalan.")
            } else {
                pick(
                    &[
                        &format!("Halo {who}, selamat datang di LIVE! Santai saja, mau request atau tanya apa hari ini?"),
                        &format!("{who} baru masuk nih, halo! Jangan malu-malu, sapa host-nya di komentar ya."),
                    ],
                    seed,
                )
                .to_string()
            };
            return Some(self.style_wrap(core, seed));
        }
        if ev.priority == Priority::Idle {
            let topic = if self.topic.is_empty() {
                "LIVE hari ini".to_string()
            } else {
                self.topic.clone()
            };
            let core = pick(
                &[
                    &format!("Sambil nunggu komentar masuk, kita masih di {topic}. Yang baru gabung, halo dulu dong."),
                    "Sepi-sepi begini enaknya ngobrol. Kalian lagi nonton dari kota mana nih?".into(),
                    &format!("Aku {name}, co-host AI di LIVE ini. Tulis pertanyaan kalian, nanti kubalas satu-satu.", name = self.name),
                    "Yang sudah tap-tap layar, terima kasih. Yang belum, jarinya jangan nganggur ya.".into(),
                ],
                seed,
            )
            .to_string();
            return Some(core);
        }
        // Comment
        if text.is_empty() || contains_bad(text, &self.banned) {
            return None;
        }
        if SENSITIVE.iter().any(|w| lower.contains(w)) {
            return Some(format!(
                "{who}, yang itu kita skip dulu ya, di sini kita fokus seru-seruan saja."
            ));
        }
        if self.persona == Persona::Peramal
            && (lower.contains("!khodam") || lower.contains("!zodiak"))
        {
            let core = if lower.contains("!khodam") {
                format!(
                    "{who}, khodam pendampingmu hari ini {} — ini hiburan saja ya, jangan dibawa serius.",
                    pick(
                        &["harimau putih yang kalem", "naga kecil suka kopi", "kucing oren penjaga rezeki", "elang yang hobi begadang"],
                        seed
                    )
                )
            } else {
                format!(
                    "{who}, ramalan zodiakmu hari ini: {} Ini hiburan saja ya.",
                    pick(
                        &["rezeki kecil datang dari arah tak terduga.", "hari baik buat mulai hal baru, pelan tapi pasti.", "jaga mood, ada kabar baik sore nanti."],
                        seed
                    )
                )
            };
            return Some(core);
        }
        let core = if lower.contains("halo") || lower.contains("hai") || lower.contains("hello") || lower == "hi" {
            format!("Halo juga {who}! Gimana kabarmu, lagi santai nonton ya?")
        } else if lower.contains("assalamualaikum") {
            format!("Waalaikumsalam {who}, selamat datang. Semoga sehat selalu ya.")
        } else if lower.contains("nama") && (lower.contains("siapa") || lower.contains("kamu")) {
            format!("Aku {}, co-host AI yang nemenin host di LIVE ini, {who}.", self.name)
        } else if lower.contains("game") || lower.contains("main apa") || lower.contains("mabar") {
            format!("{who}, host lagi fokus main, kamu tim nonton santai atau tim ikut mabar nih?")
        } else if lower.contains("dari mana") || lower.contains("asal") || lower.contains("tinggal") {
            format!("{who} nanya asal ya, host lagi LIVE dari markasnya. Kamu sendiri nonton dari mana?")
        } else if lower.contains("harga") || lower.contains("berapa") {
            format!("Soal harga, {who}, cek info resmi dari host ya biar tidak salah. Aku tidak mau asal sebut angka.")
        } else if lower.contains("jadwal") || lower.contains("live jam") || lower.contains("kapan live") {
            format!("{who}, jadwal LIVE biasanya diumumkan host. Follow dulu biar dapat notif pas mulai.")
        } else if lower.contains("makasih") || lower.contains("terima kasih") || lower.contains("thanks") {
            format!("Sama-sama {who}, senang bisa nemenin. Tetap di sini ya, masih seru.")
        } else if lower.contains("follow") || lower.contains("sudah follow") {
            format!("Mantap {who}, makasih sudah follow. Kamu resmi bagian dari keluarga LIVE ini.")
        } else if lower.contains("lag") || lower.contains("ngelag") || lower.contains("patah") {
            format!("{who}, kalau gambar patah-patah coba turunkan kualitas video atau cek sinyalmu ya.")
        } else if lower.contains("suara") || lower.contains("tidak dengar") || lower.contains("ga dengar") {
            format!("{who}, suaraku harusnya masuk. Coba naikkan volume, kalau masih hilang kabari host ya.")
        } else if lower.contains('?') {
            pick(
                &[
                    &format!("Pertanyaan bagus {who}. Menurutku jawabannya tergantung situasi, tapi host pasti punya pendapat sendiri, kita dengar dia juga ya."),
                    &format!("{who} nanya itu ya. Aku catat, sambil host jawab, yang lain boleh ikut nimbrung di komentar."),
                    &format!("Hmm {who}, itu pertanyaan yang sering muncul. Singkatnya: bisa, asal pelan-pelan dan konsisten."),
                ],
                seed,
            )
            .to_string()
        } else {
            pick(
                &[
                    &format!("Siap {who}, komentar kamu kubaca. Lanjut, siapa lagi mau nimbrung?"),
                    &format!("{who} hadir dengan komentarnya. Makasih sudah meramaikan LIVE ini."),
                    &format!("Oke {who}, dicatat. Host lagi fokus, aku yang nemenin ngobrol di sini."),
                    &format!("Nah {who} ngomong begitu, aku setuju setengah, sisanya biar host yang nilai."),
                ],
                seed,
            )
            .to_string()
        };
        Some(self.style_wrap(core, seed))
    }
    pub fn gemini_prompt(&self, ev: &Event) -> String {
        format!(
            "Kamu {} , AI co-host LIVE TikTok. Persona: {}. Topik LIVE: {}. Balas komentar penonton bernama {} : \"{}\" dalam bahasa Indonesia, 1-2 kalimat, sebut namanya, kasual. Dilarang membahas politik, agama, SARA. Jangan mengaku manusia. Kata terlarang: {}.",
            self.name,
            self.persona.tone(),
            if self.topic.is_empty() { "umum" } else { &self.topic },
            safe_name(&ev.user),
            ev.text.chars().take(200).collect::<String>(),
            self.banned
        )
    }
}

/// Priority queue with dedupe + spam filter. Gift first.
pub struct Queue {
    items: VecDeque<Event>,
    seen: HashSet<u64>,
    pub dropped: u64,
}
impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}
impl Queue {
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
            seen: HashSet::new(),
            dropped: 0,
        }
    }
    pub fn push(&mut self, ev: Event, banned: &str) -> bool {
        if ev.priority == Priority::Comment {
            let t = ev.text.trim();
            if t.is_empty()
                || t.chars().count() > 180
                || contains_bad(t, banned)
                || t.chars().filter(|c| c.is_alphabetic()).count() < 2
            {
                self.dropped += 1;
                return false;
            }
        }
        let key = seed_of(&ev.user.to_ascii_lowercase()) ^ seed_of(&ev.text.to_ascii_lowercase());
        if ev.priority != Priority::Gift && !self.seen.insert(key) {
            self.dropped += 1;
            return false;
        }
        if self.seen.len() > 4000 {
            self.seen.clear();
        }
        // Insert keeping priority order (gift front), FIFO within.
        let pos = self
            .items
            .iter()
            .position(|e| e.priority < ev.priority)
            .unwrap_or(self.items.len());
        self.items.insert(pos, ev);
        while self.items.len() > 30 {
            self.items.pop_back();
        }
        true
    }
    pub fn pop(&mut self) -> Option<Event> {
        self.items.pop_front()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

// ---- shared HUD state for the compositor ----
#[derive(Clone, Default)]
pub struct HudState {
    pub enabled: bool,
    pub name: String,
    pub caption: String,
    pub viewer: String,
    pub speaking_until: Option<Instant>,
    pub gift_until: Option<Instant>,
    pub brain: String,
}
static HUD: Mutex<Option<HudState>> = Mutex::new(None);
pub fn set_hud(state: HudState) {
    *HUD.lock().unwrap() = Some(state);
}
pub fn hud() -> HudState {
    HUD.lock().unwrap().clone().unwrap_or_default()
}
impl HudState {
    pub fn speaking(&self) -> bool {
        self.speaking_until.map(|t| t > Instant::now()).unwrap_or(false)
    }
    pub fn gift_active(&self) -> bool {
        self.gift_until.map(|t| t > Instant::now()).unwrap_or(false)
    }
    /// Mouth/level 0..1 while speaking (deterministic wobble).
    pub fn level(&self) -> f32 {
        if !self.speaking() {
            return 0.0;
        }
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0) as f32;
        0.35 + 0.65 * ((t / 90.0).sin().abs())
    }
}
pub fn speak_duration(text: &str) -> Duration {
    Duration::from_millis(900 + (text.chars().count() as u64) * 62)
}

// ---- Gemini key storage (DPAPI on Windows via platform protect) ----
fn key_path() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .ok()
            .map(|a| std::path::PathBuf::from(a).join("AdiStudio/gemini-key.bin"))
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME")
            .ok()
            .map(|h| std::path::PathBuf::from(h).join(".local/share/AdiStudio/gemini-key.bin"))
    }
}
pub fn save_gemini_key(key: &str) -> Result<(), String> {
    let path = key_path().ok_or("folder data tidak ditemukan")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, crate::platform::protect_bytes(key.trim().as_bytes()))
        .map_err(|e| e.to_string())
}
pub fn load_gemini_key() -> Option<String> {
    let data = std::fs::read(key_path()?).ok()?;
    let plain = crate::platform::unprotect_bytes(&data);
    let key = String::from_utf8(plain).ok()?.trim().to_string();
    (!key.is_empty()).then_some(key)
}
pub fn delete_gemini_key() {
    if let Some(p) = key_path() {
        let _ = std::fs::remove_file(p);
    }
}
pub fn masked_key(key: &str) -> String {
    let tail: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••{tail}")
}

/// One Gemini generateContent call. Key goes only to Google's
/// endpoint in the x-goog-api-key header, never logged.
pub fn gemini_reply(key: &str, prompt: &str) -> Result<String, String> {
    let body = serde_json::json!({
        "contents": [{"parts": [{"text": prompt}]}],
        "generationConfig": {"maxOutputTokens": 120, "temperature": 0.8}
    })
    .to_string();
    let resp = crate::platform::https_request(
        "POST",
        "generativelanguage.googleapis.com",
        "/v1beta/models/gemini-2.0-flash:generateContent",
        &[
            ("Content-Type".into(), "application/json".into()),
            ("x-goog-api-key".into(), key.to_string()),
        ],
        Some(body.as_bytes()),
    )?;
    if resp.status != 200 {
        return Err(format!("Gemini HTTP {}", resp.status));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
    let text = v["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        Err("Gemini menjawab kosong".into())
    } else {
        Ok(text.chars().take(300).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ev(user: &str, text: &str, p: Priority) -> Event {
        Event {
            user: user.into(),
            text: text.into(),
            priority: p,
            gift_name: String::new(),
        }
    }
    #[test]
    fn template_mentions_viewer_and_filters_bad() {
        let mut b = Brain::new(Persona::Jarvis, "Jarvis", "game bola", "");
        let r = b.reply(&ev("Rina", "halo bang", Priority::Comment)).unwrap();
        assert!(r.contains("Rina"), "{r}");
        assert!(b.reply(&ev("x", "anjing lu", Priority::Comment)).is_none());
        let g = b
            .reply(&Event {
                gift_name: "Mawar".into(),
                ..ev("Budi", "", Priority::Gift)
            })
            .unwrap();
        assert!(g.contains("Budi") && g.contains("Mawar"));
        let idle = b.reply(&ev("", "", Priority::Idle)).unwrap();
        assert!(!idle.is_empty());
    }
    #[test]
    fn risky_names_masked() {
        assert_eq!(safe_name("anjing123"), "kak");
        assert_eq!(safe_name("081234567890"), "kak");
        assert_eq!(safe_name("@Rina_99"), "Rina_99");
    }
    #[test]
    fn queue_priority_and_dedupe() {
        let mut q = Queue::new();
        assert!(q.push(ev("a", "halo semua", Priority::Comment), ""));
        assert!(!q.push(ev("a", "halo semua", Priority::Comment), ""));
        assert!(q.push(ev("b", "", Priority::Gift), ""));
        assert_eq!(q.pop().unwrap().priority, Priority::Gift);
        assert!(!q.push(ev("c", "anjing", Priority::Comment), ""));
    }
    #[test]
    fn peramal_commands_after_gift_persona() {
        let mut b = Brain::new(Persona::Peramal, "Jarvis", "", "");
        let r = b.reply(&ev("Sari", "!khodam", Priority::Comment)).unwrap();
        assert!(r.contains("Sari") && r.contains("hiburan"));
    }
}
