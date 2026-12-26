//! AI Co-host ("Adi AI"): free template brain + optional user Gemini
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
    AdiAi,
    Penyayang,
    Penjilat,
    Sarjana,
    Peramal,
}
impl Persona {
    pub fn label(self) -> &'static str {
        match self {
            Persona::AdiAi => "Adi AI (kasual, percaya diri, suka bercanda)",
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
            _ => Persona::AdiAi,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Persona::AdiAi => "adi-ai",
            Persona::Penyayang => "penyayang",
            Persona::Penjilat => "penjilat",
            Persona::Sarjana => "sarjana",
            Persona::Peramal => "peramal",
        }
    }
    fn tone(self) -> &'static str {
        match self {
            Persona::AdiAi => "kasual, percaya diri, suka bercanda ringan",
            Persona::Penyayang => "lembut, perhatian, menyemangati",
            Persona::Penjilat => "memuji penonton habis-habisan tapi tetap sopan",
            Persona::Sarjana => "pintar, suka fakta singkat, tetap santai",
            Persona::Peramal => "mistis jenaka, ramalan hiburan saja",
        }
    }
}

/// Default Adi AI persona: a fun Indonesian LIVE host, not a formal
/// assistant. Editable in Persona & settings, stored in the profile.
pub const DEFAULT_PERSONA_TEXT: &str = "Host LIVE Indonesia yang asik dan ramah: ngobrol santai sama viewer kayak teman nongkrong, lucu secukupnya, hangat, pede, cepat nangkap candaan. Sapa viewer pakai namanya, bikin mereka betah dan mau komentar lagi. Bukan asisten formal, bukan guru, tidak ceramah, tidak kaku.";
/// Bounded Gemini context: only the last few turns travel with each
/// request (quota + speed + no rambling from a huge history).
pub const CONTEXT_TURNS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Priority {
    Idle = 0,
    NewViewer = 1,
    /// Like burst / share / follow thanks (aggregated, never spam).
    Social = 2,
    Comment = 3,
    Gift = 4,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub user: String,
    pub text: String,
    pub priority: Priority,
    pub gift_name: String,
    /// Viewer profile-photo URL from the event (empty = initial).
    pub avatar_url: String,
    /// Gift coin/diamond value when known (0 = unknown).
    pub gift_coins: u64,
    /// Comment already read aloud while Gemini was thinking
    /// (latency pipeline); speak only the reply then.
    pub preread: bool,
}
impl Event {
    pub fn new(user: &str, text: &str, priority: Priority) -> Self {
        Self { user: user.into(), text: text.into(), priority,
               gift_name: String::new(), avatar_url: String::new(), gift_coins: 0, preread: false }
    }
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


/// Whole-word tokens (lowercase alphanumeric runs). Intent/filter
/// matching must use these, never raw substrings: "lagi" is not "lag".
pub fn words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}
pub fn has_word(text: &str, word: &str) -> bool {
    words(text).iter().any(|w| w == word)
}
pub fn has_any_word(text: &str, list: &[&str]) -> bool {
    let ws = words(text);
    list.iter().any(|w| ws.iter().any(|x| x == w))
}
pub fn has_phrase(text: &str, phrase: &str) -> bool {
    let ws = words(text);
    let ps = words(phrase);
    !ps.is_empty()
        && ws
            .windows(ps.len())
            .any(|win| win.iter().zip(&ps).all(|(a, b)| a == b))
}

pub fn contains_bad(text: &str, extra_banned: &str) -> bool {
    PROFANITY.iter().any(|w| has_phrase(text, w))
        || extra_banned
            .split(',')
            .map(|w| w.trim())
            .filter(|w| w.chars().count() >= 3)
            .any(|w| has_phrase(text, w))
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
    pub persona_text: String,
    pub name: String,
    pub topic: String,
    pub banned: String,
    seen_users: HashSet<String>,
    counter: u64,
    /// Last turns (viewer line, Adi reply), bounded to CONTEXT_TURNS.
    history: VecDeque<(String, String)>,
}
impl Brain {
    pub fn new(persona: Persona, name: &str, topic: &str, banned: &str) -> Self {
        Self {
            persona,
            persona_text: DEFAULT_PERSONA_TEXT.into(),
            name: if name.trim().is_empty() {
                "Adi AI".into()
            } else {
                name.trim().into()
            },
            topic: topic.trim().into(),
            banned: banned.into(),
            seen_users: HashSet::new(),
            counter: 0,
            history: VecDeque::new(),
        }
    }
    pub fn set_persona_text(&mut self, text: &str) {
        let t = text.trim();
        self.persona_text = if t.is_empty() {
            DEFAULT_PERSONA_TEXT.into()
        } else {
            t.chars().take(600).collect()
        };
    }
    /// Remember one delivered turn for bounded context. Lines are
    /// truncated so a long comment/reply never bloats the prompt.
    pub fn remember(&mut self, ev: &Event, reply: &str) {
        let who = safe_name(&ev.user);
        let viewer = match ev.priority {
            Priority::Comment => format!("{who}: {}", ev.text.trim()),
            Priority::Gift => format!("{who} kirim gift {}", ev.gift_name.trim()),
            Priority::Social => format!("{who} {}", ev.gift_name.trim()),
            Priority::NewViewer => format!("{who} baru gabung"),
            Priority::Idle => return,
        };
        self.history.push_back((
            viewer.chars().take(80).collect(),
            reply.trim().chars().take(120).collect(),
        ));
        while self.history.len() > CONTEXT_TURNS {
            self.history.pop_front();
        }
    }
    pub fn history_len(&self) -> usize { self.history.len() }
    pub fn take_history(&mut self) -> VecDeque<(String, String)> {
        std::mem::take(&mut self.history)
    }
    pub fn restore_history(&mut self, h: VecDeque<(String, String)>) {
        self.history = h;
        while self.history.len() > CONTEXT_TURNS {
            self.history.pop_front();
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
        if ev.priority == Priority::Gift
            && has_any_word(&ev.gift_name.to_ascii_lowercase(), &["donat", "donut", "doughnut"])
        {
            // "HYPE ME UP" prompt action: a donut gift really does
            // trigger the hype shout-out (and jumps the queue like
            // every gift).
            return Some(format!(
                "HYPE! {who} kirim donat, energi LIVE langsung naik! Semua tap-tap layar, kita gas terus!"
            ));
        }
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
        if ev.priority == Priority::Social {
            // gift_name carries the social kind: like/share/follow.
            let core = match ev.gift_name.as_str() {
                "share" => format!(
                    "Makasih banyak {who} sudah bagikan LIVE ini! Semoga yang kamu ajak ikut seru-seruan di sini."
                ),
                "follow" => format!(
                    "{who} baru follow nih, makasih banyak! Selamat bergabung, jangan lupa nyalakan notif LIVE-nya."
                ),
                _ => format!(
                    "Makasih {who} dan teman-teman yang sudah tap-tap layar! Like kalian bikin LIVE ini makin ramai."
                ),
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
        if ev.priority == Priority::Idle && text == "__opening__" {
            // The AI opens the show by itself; the host stays behind
            // the screen and never has to speak or appear.
            let topic = if self.topic.is_empty() {
                "LIVE hari ini".to_string()
            } else {
                self.topic.clone()
            };
            return Some(format!(
                "Halo semuanya, selamat datang! Aku {}, AI host yang nemenin kalian di {topic}. Tulis komentar atau pertanyaan kalian, nanti kubalas satu-satu. Yang mau dijawab duluan, kirim gift mawar ya!",
                self.name
            ));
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
        if SENSITIVE.iter().any(|w| has_phrase(&lower, w)) {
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
        let greeting = has_any_word(&lower, &["halo", "hallo", "hai", "hello", "hi", "hey"]);
        let activity = has_phrase(&lower, "lagi main apa")
            || has_phrase(&lower, "main apa")
            || has_any_word(&lower, &["ngapain", "mabar", "game", "gaming"])
            || (has_word(&lower, "lagi")
                && has_any_word(&lower, &["apa", "main", "ngapain", "live"]));
        let core = if lower.contains("assalamualaikum") {
            format!("Waalaikumsalam {who}, selamat datang. Semoga sehat selalu ya.")
        } else if activity {
            let topic = if self.topic.is_empty() {
                "LIVE-nya".to_string()
            } else {
                self.topic.clone()
            };
            format!("Halo {who}! Host lagi jalanin {topic}, aku nemenin ngobrol di sini. Kamu baru gabung atau sudah dari tadi?")
        } else if has_word(&lower, "nama")
            && has_any_word(&lower, &["siapa", "kamu", "lu", "anda"])
        {
            format!("Aku {}, co-host AI yang nemenin host di LIVE ini, {who}.", self.name)
        } else if greeting {
            format!("Halo juga {who}! Gimana kabarmu, lagi santai nonton ya?")
        } else if has_phrase(&lower, "dari mana")
            || has_any_word(&lower, &["asal", "tinggal"])
        {
            format!("{who} nanya asal ya, host lagi LIVE dari markasnya. Kamu sendiri nonton dari mana?")
        } else if has_any_word(&lower, &["harga", "berapa"]) {
            format!("Soal harga, {who}, cek info resmi dari host ya biar tidak salah. Aku tidak mau asal sebut angka.")
        } else if has_word(&lower, "jadwal")
            || has_phrase(&lower, "live jam")
            || has_phrase(&lower, "kapan live")
        {
            format!("{who}, jadwal LIVE biasanya diumumkan host. Follow dulu biar dapat notif pas mulai.")
        } else if has_any_word(&lower, &["makasih", "thanks"])
            || has_phrase(&lower, "terima kasih")
        {
            format!("Sama-sama {who}, senang bisa nemenin. Tetap di sini ya, masih seru.")
        } else if has_word(&lower, "follow") {
            format!("Mantap {who}, makasih sudah follow. Kamu resmi bagian dari keluarga LIVE ini.")
        } else if has_any_word(&lower, &["lag", "ngelag", "patah", "buffering", "lemot"]) {
            format!("{who}, kalau gambar patah-patah coba turunkan kualitas video atau cek sinyalmu ya.")
        } else if has_word(&lower, "suara")
            || has_phrase(&lower, "tidak dengar")
            || has_phrase(&lower, "ga dengar")
            || has_phrase(&lower, "gak dengar")
        {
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
    /// (max sentences, max chars, max output tokens) per event kind:
    /// short enough to be spoken by TTS without lecturing.
    pub fn reply_budget(ev: &Event) -> (usize, usize, u32) {
        match ev.priority {
            Priority::Comment => (2, 220, 90),
            Priority::Gift => (2, 180, 80),
            Priority::Social | Priority::NewViewer => (1, 140, 60),
            Priority::Idle if ev.text == "__opening__" => (3, 280, 110),
            Priority::Idle => (2, 200, 80),
        }
    }
    pub fn gemini_prompt(&self, ev: &Event) -> String {
        let task = match ev.priority {
            Priority::Gift => format!(
                "Penonton {} baru memberi gift {}. Ucapkan terima kasih heboh dan sebut gift-nya.",
                safe_name(&ev.user), ev.gift_name
            ),
            Priority::Social => format!(
                "Penonton {} baru {}. Ucapkan terima kasih singkat.",
                safe_name(&ev.user),
                match ev.gift_name.as_str() {
                    "like" => "tap-tap layar (like)",
                    "share" => "membagikan LIVE ini",
                    "follow" => "follow akun ini",
                    _ => "hadir di LIVE",
                }
            ),
            Priority::Idle if ev.text == "__opening__" => {
                "Buka LIVE ini: sapa penonton, perkenalkan dirimu, ajak komentar dan tap-tap.".into()
            }
            Priority::Idle => {
                "LIVE lagi sepi. Ngobrol santai satu topik ringan, ajak penonton komentar.".into()
            }
            Priority::NewViewer => format!(
                "Penonton {} baru bergabung. Sapa dan sambut dia.",
                safe_name(&ev.user)
            ),
            Priority::Comment => format!(
                "Balas komentar penonton bernama {} : \"{}\", sebut namanya.",
                safe_name(&ev.user),
                ev.text.chars().take(200).collect::<String>()
            ),
        };
        let (sentences, chars, _) = Self::reply_budget(ev);
        let context = if self.history.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = self
                .history
                .iter()
                .map(|(v, a)| format!("- {v} -> {a}"))
                .collect();
            format!(
                "\nKonteks singkat ({} giliran terakhir saja, jangan diulang):\n{}",
                lines.len(),
                lines.join("\n")
            )
        };
        format!(
            "Kamu {}, AI host LIVE TikTok. Persona: {} Gaya bicara: {}. Topik LIVE: {}.{}\nTugas: {}\nAturan wajib: bahasa Indonesia kasual seperti ngobrol, MAKSIMAL {} kalimat pendek dan {} karakter total, langsung ke jawaban tanpa pembuka basa-basi, tanpa markdown, tanpa daftar, tanpa emoji berlebihan, cocok dibacakan suara. Dilarang membahas politik, agama, SARA. Jangan mengaku manusia. Kata terlarang: {}.",
            self.name,
            self.persona_text,
            self.persona.tone(),
            if self.topic.is_empty() { "umum" } else { &self.topic },
            context,
            task,
            sentences,
            chars,
            if self.banned.trim().is_empty() { "-" } else { &self.banned }
        )
    }
}

/// Priority queue with dedupe + spam filter. Gift first.
pub struct Queue {
    items: VecDeque<Event>,
    seen: std::collections::HashMap<u64, Instant>,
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
            seen: std::collections::HashMap::new(),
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
        // Dedupe across the two event paths (websocket + DOM reader,
        // Ximena 00:39: everything arrived twice). Same kind + user +
        // text/gift inside 20 s = same event, answer once. Gift is
        // included (combo count changes make legit repeats distinct).
        let key = seed_of(&format!(
            "{:?}|{}|{}|{}|{}",
            ev.priority,
            ev.user.to_ascii_lowercase(),
            ev.text.trim().to_ascii_lowercase(),
            ev.gift_name.to_ascii_lowercase(),
            ev.gift_coins
        ));
        let now = Instant::now();
        if let Some(at) = self.seen.get(&key) {
            if now.duration_since(*at) < Duration::from_secs(20) {
                self.dropped += 1;
                return false;
            }
        }
        // Burst aggregation (1.0.33): join/like/share/follow floods
        // merge into ONE queued greeting naming a few people,
        // never one utterance per person.
        if matches!(ev.priority, Priority::Social | Priority::NewViewer) {
            if let Some(existing) = self.items.iter_mut().find(|e| {
                e.priority == ev.priority && e.gift_name == ev.gift_name
            }) {
                let name = safe_name(&ev.user);
                if !existing.user.contains(&name) && existing.user.matches(',').count() < 3 {
                    existing.user = format!("{}, {}", existing.user, name);
                }
                self.seen.insert(key, now);
                return true;
            }
        }
        self.seen.insert(key, now);
        if self.seen.len() > 4000 {
            self.seen.retain(|_, at| now.duration_since(*at) < Duration::from_secs(20));
        }
        // Insert keeping priority order (gift front). Comments are
        // LIFO (newest first, 1.0.32 latency): a fresh comment must
        // not wait behind a long stale queue; older comments beyond
        // the newest five are dropped instead of answered late.
        let is_question = ev.priority == Priority::Comment
            && (ev.text.contains('?')
                || has_any_word(&ev.text.to_ascii_lowercase(), &["apa", "kenapa", "gimana", "bagaimana", "kapan", "siapa", "dimana", "berapa"]));
        let pos = self
            .items
            .iter()
            .position(|e| {
                e.priority < ev.priority
                    || (is_question && e.priority == Priority::Comment && !e.text.contains('?'))
            })
            .unwrap_or(self.items.len());
        self.items.insert(pos, ev);
        let mut comments = 0;
        self.items.retain(|e| {
            if e.priority == Priority::Comment {
                comments += 1;
                comments <= 4
            } else {
                true
            }
        });
        // Hard caps per kind: queue never piles up for minutes;
        // lowest priority is dropped first when full.
        let cap = |p: Priority| match p {
            Priority::Gift => 6,
            Priority::Comment => 4,
            Priority::Social => 2,
            Priority::NewViewer => 1,
            Priority::Idle => 1,
        };
        for p in [Priority::Idle, Priority::NewViewer, Priority::Social, Priority::Comment, Priority::Gift] {
            let mut n = 0;
            self.items.retain(|e| {
                if e.priority == p {
                    n += 1;
                    n <= cap(p)
                } else {
                    true
                }
            });
        }
        while self.items.len() > 12 {
            self.items.pop_back();
            self.dropped += 1;
        }
        true
    }
    /// Manual test comments always get through (repeat clicks too);
    /// only empty/profanity are refused, with the exact reason.
    pub fn push_manual(&mut self, ev: Event, banned: &str) -> Result<(), &'static str> {
        let t = ev.text.trim();
        if t.is_empty() {
            return Err("empty");
        }
        if contains_bad(t, banned) {
            return Err("profanity");
        }
        let key = seed_of(&format!(
            "{:?}|{}|{}|{}|{}",
            ev.priority,
            ev.user.to_ascii_lowercase(),
            ev.text.trim().to_ascii_lowercase(),
            ev.gift_name.to_ascii_lowercase(),
            ev.gift_coins
        ));
        self.seen.remove(&key);
        let pos = self
            .items
            .iter()
            .position(|e| e.priority < ev.priority)
            .unwrap_or(self.items.len());
        self.items.insert(pos, ev);
        Ok(())
    }
    pub fn pop(&mut self) -> Option<Event> {
        self.items.pop_front()
    }
    pub fn peek_priority(&self) -> Option<Priority> {
        self.items.front().map(|e| e.priority)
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
    /// Question/gift card shown above the head (the event being
    /// answered right now). Empty user/text = no card.
    pub question_user: String,
    pub question_text: String,
    pub gift_name: String,
    /// "orange" | "blue" | "green" | "purple"
    pub color: String,
    /// "head" (full-screen wireframe host) | "ring" (corner overlay)
    pub style: String,
    pub speak_started: Option<Instant>,
    pub speak_dur: Duration,
    /// Comment reader is actually connected to the LIVE page; gift
    /// prompts are only drawn then (they promise a real action).
    pub reader_live: bool,
    /// Viewer profile photo for the narration box (empty = initial).
    pub question_avatar: String,
    /// Narration box flow (1.0.25): while `read_frac` of the speech
    /// plays, the box shows the viewer's comment being read aloud;
    /// after that it shows Adi AI's answer. read_text empty = answer
    /// only (idle/opening).
    pub read_text: String,
    pub read_frac: f32,
    /// Active gift effect: rose|heart|donut|plasma|crown|"" .
    pub gift_effect: String,
    /// Real gift-goal tally (coins from actual gifts) + target.
    pub gift_goal_current: u64,
    pub gift_goal_target: u64,
    /// Head-browser status for stage + panel: empty once her head
    /// frame is arriving; otherwise why it is still waiting
    /// (starting / browser error). Never a substitute head.
    pub head_status: String,
}

/// Which stage effect a real gift triggers, by name then coin tier:
/// rose = neon pink pulse, finger heart = cyber blue + glasses &
/// headset, donut = solar flare + dance sway, big gift = void
/// plasma lightning, biggest = gold crown + everything.
pub fn gift_effect_for(gift_name: &str, coins: u64) -> &'static str {
    let n = gift_name.to_ascii_lowercase();
    if coins >= 1000 || n.contains("lion") || n.contains("universe") || n.contains("castle") {
        "crown"
    } else if coins >= 100 || n.contains("galaxy") || n.contains("rocket") || n.contains("sports car") {
        "plasma"
    } else if n.contains("donut") || n.contains("doughnut") || n.contains("donat") {
        "donut"
    } else if n.contains("heart") || n.contains("hati") {
        "heart"
    } else {
        "rose"
    }
}

/// Base RGB for a wireframe head colour name.
pub fn head_color(name: &str) -> [u8; 3] {
    match name {
        "blue" => [86, 178, 255],
        "green" => [74, 222, 128],
        "purple" => [192, 132, 252],
        _ => [255, 122, 61], // orange, the reference default
    }
}

/// Karaoke caption chunk: the caption is shown a few words at a
/// time, advancing with speech progress (0..1 over the TTS
/// duration estimate), like the reference host captions.
pub fn karaoke_chunk(caption: &str, progress: f32) -> String {
    let words: Vec<&str> = caption.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    let per = 3usize;
    let chunks = words.len().div_ceil(per);
    let idx = ((progress.clamp(0.0, 0.999) * chunks as f32) as usize).min(chunks - 1);
    words[idx * per..((idx + 1) * per).min(words.len())].join(" ")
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
        // Actual TTS playback wins: once audio is playing, the
        // label follows it and stops when it stops.
        if crate::audio::tts_is_playing() {
            return true;
        }
        self.speaking_until.map(|t| t > Instant::now()).unwrap_or(false)
    }
    pub fn gift_active(&self) -> bool {
        self.gift_until.map(|t| t > Instant::now()).unwrap_or(false)
    }
    /// Speech progress 0..1 for the karaoke caption.
    pub fn speak_progress(&self) -> f32 {
        match self.speak_started {
            Some(t) if self.speak_dur.as_millis() > 0 => {
                (t.elapsed().as_secs_f32() / self.speak_dur.as_secs_f32()).clamp(0.0, 1.0)
            }
            _ => 1.0,
        }
    }
    /// Mouth level 0..1 while speaking: human-like chatter, not a
    /// held-open jaw. Syllable-rate open/close (~4.5/s) with short
    /// closures between syllables and a breath pause roughly every
    /// 1.4 s; fully closed when not speaking.
    pub fn level(&self) -> f32 {
        // Mouth follows the REAL TTS audio envelope frame by frame
        // (1.0.32, Ximena: voice stops -> mouth stops). No timer
        // guessing: silence/pauses/finished audio = mouth closed.
        crate::audio::tts_level_now().unwrap_or(0.0)
    }
}
/// Deterministic mouth envelope at speech time `t` seconds.
pub fn mouth_level_at(t: f32) -> f32 {
    // Breath pause: last 0.22 s of every 1.4 s the mouth closes.
    if t % 1.4 > 1.18 {
        return 0.0;
    }
    // Syllable cycle 0.22 s: open peak mid-syllable, closed at edges.
    let ph = (t % 0.22) / 0.22;
    let open = (ph * std::f32::consts::PI).sin().powf(1.6);
    // Vary syllable strength so it does not look metronomic.
    let idx = (t / 0.22) as u32;
    let strength = 0.55 + 0.45 * (((idx.wrapping_mul(2654435761)) >> 24) as f32 / 255.0);
    (open * strength).clamp(0.0, 1.0)
}

/// Punctuation polish so TTS intonation sounds natural: questions
/// end with ?, exclamations stay lively, run-on replies get a
/// breath comma, no markdown/emoji clutter.
pub fn speak_polish(text: &str) -> String {
    let mut t: String = text.chars().filter(|c| !matches!(c, '*' | '#' | '`')).collect();
    t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = t.to_ascii_lowercase();
    let question = has_any_word(&lower, &["apa", "kenapa", "gimana", "bagaimana", "kapan", "siapa", "berapa", "mau", "sudah", "udah"])
        && (lower.contains("?") || lower.starts_with("apa") || lower.contains(" ya"));
    if question && !t.ends_with('?') {
        t = format!("{}?", t.trim_end_matches(['.', '!']));
    } else if !t.ends_with(['.', '!', '?']) {
        t.push('.');
    }
    t
}

pub fn speak_duration(text: &str) -> Duration {
    Duration::from_millis(900 + (text.chars().count() as u64) * 62)
}

// ---- Gemini key storage (DPAPI on Windows via platform protect) ----
// Unlimited keys, stored as one DPAPI-protected JSON array. The old
// single-key file migrates into the list on first load.
fn data_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .ok()
            .map(|a| std::path::PathBuf::from(a).join("AdiStudio"))
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME")
            .ok()
            .map(|h| std::path::PathBuf::from(h).join(".local/share/AdiStudio"))
    }
}
fn key_path() -> Option<std::path::PathBuf> {
    data_dir().map(|d| d.join("gemini-key.bin"))
}
fn keys_path() -> Option<std::path::PathBuf> {
    data_dir().map(|d| d.join("gemini-keys.bin"))
}
fn clean_keys(keys: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let k = k.trim().to_string();
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}
pub fn save_gemini_keys(keys: &[String]) -> Result<(), String> {
    let path = keys_path().ok_or("folder data tidak ditemukan")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string(&clean_keys(keys.to_vec())).map_err(|e| e.to_string())?;
    std::fs::write(&path, crate::platform::protect_bytes(json.as_bytes()))
        .map_err(|e| e.to_string())?;
    // The list supersedes the legacy single-key file.
    if let Some(old) = key_path() {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}
pub fn load_gemini_keys() -> Vec<String> {
    if let Some(path) = keys_path() {
        if let Ok(data) = std::fs::read(&path) {
            let plain = crate::platform::unprotect_bytes(&data);
            if let Ok(keys) = serde_json::from_slice::<Vec<String>>(&plain) {
                return clean_keys(keys);
            }
        }
    }
    // Migrate the legacy single key into the list.
    if let Some(key) = load_legacy_gemini_key() {
        let keys = vec![key];
        let _ = save_gemini_keys(&keys);
        return keys;
    }
    Vec::new()
}
fn load_legacy_gemini_key() -> Option<String> {
    let data = std::fs::read(key_path()?).ok()?;
    let plain = crate::platform::unprotect_bytes(&data);
    let key = String::from_utf8(plain).ok()?.trim().to_string();
    (!key.is_empty()).then_some(key)
}
pub fn add_gemini_key(key: &str) -> Result<usize, String> {
    let mut keys = load_gemini_keys();
    let key = key.trim().to_string();
    if !keys.contains(&key) {
        keys.push(key);
    }
    save_gemini_keys(&keys)?;
    Ok(keys.len())
}
pub fn remove_gemini_key(idx: usize) -> Result<usize, String> {
    let mut keys = load_gemini_keys();
    if idx < keys.len() {
        keys.remove(idx);
    }
    save_gemini_keys(&keys)?;
    Ok(keys.len())
}
pub fn save_gemini_key(key: &str) -> Result<(), String> {
    add_gemini_key(key).map(|_| ())
}
pub fn load_gemini_key() -> Option<String> {
    load_gemini_keys().into_iter().next()
}
pub fn delete_gemini_key() {
    let _ = save_gemini_keys(&[]);
}
pub fn masked_key(key: &str) -> String {
    let tail: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••{tail}")
}

/// Gemini models in order: Google's current suggestion first, then
/// the latest alias, then a known-stable fallback. A 404 (model
/// retired) automatically tries the next model instead of failing
/// the reply (Ximena 22:53: pinned 2.0-flash retired under her).
pub const GEMINI_MODELS: [&str; 5] = [
    // Fastest first for live comment latency (1.0.32); heavier
    // models remain as automatic fallback on 404/429/503.
    "gemini-2.5-flash-lite",
    "gemini-flash-lite-latest",
    "gemini-3.8-flash",
    "gemini-flash-latest",
    "gemini-2.5-flash",
];
static GEMINI_STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static GEMINI_MODEL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Live Gemini attempt status for the panel ("mencoba ulang…"),
/// so a slow connection never looks like silent death.
pub fn gemini_status() -> String {
    GEMINI_STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}
pub fn gemini_active_model() -> String {
    let m = GEMINI_MODEL.lock().map(|s| s.clone()).unwrap_or_default();
    if m.is_empty() { GEMINI_MODELS[0].to_string() } else { m }
}
fn set_gemini_status(s: String) {
    if let Ok(mut g) = GEMINI_STATUS.lock() { *g = s; }
}

/// Human stage for a network failure: DNS / connect timeout / TLS /
/// read timeout, with the likely fix. Never raw OS error soup.
pub fn human_net_error(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("dns") || l.contains("resolve") || l.contains("no such host") {
        format!("DNS ke Google gagal, cek internet/DNS ({e})")
    } else if l.contains("proxy") {
        format!("Proxy sistem bermasalah untuk koneksi ke Google ({e})")
    } else if l.contains("tls") || l.contains("certificate") {
        format!("TLS ke Google gagal, cek jam/antivirus yang menyadap HTTPS ({e})")
    } else if l.contains("10060") || l.contains("timed out") || l.contains("timeout") {
        format!("Koneksi ke Google timeout, cek internet/firewall/antivirus ({e})")
    } else if l.contains("10061") || l.contains("refused") {
        format!("Koneksi ke Google ditolak, cek firewall/antivirus ({e})")
    } else {
        format!("Koneksi ke Google gagal, cek internet/firewall ({e})")
    }
}

/// Enforce the spoken-length budget even if the model rambles:
/// strip markdown, collapse whitespace, cut at a sentence boundary
/// inside the char budget (word boundary as last resort).
pub fn trim_reply(text: &str, max_chars: usize) -> String {
    let clean: String = text
        .chars()
        .filter(|c| !matches!(c, '*' | '#' | '`' | '_'))
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max_chars {
        return clean;
    }
    let head: String = clean.chars().take(max_chars).collect();
    if let Some(pos) = head.rfind(['.', '!', '?']) {
        if pos > max_chars / 3 {
            return head[..=pos].trim().to_string();
        }
    }
    match head.rfind(' ') {
        Some(pos) => format!("{}…", head[..pos].trim()),
        None => head,
    }
}

fn gemini_call_model(key: &str, model: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    let body = serde_json::json!({
        "contents": [{"parts": [{"text": prompt}]}],
        "generationConfig": {"maxOutputTokens": max_tokens, "temperature": 0.7}
    })
    .to_string();
    let resp = crate::platform::https_request_pooled(
        "POST",
        "generativelanguage.googleapis.com",
        &format!("/v1beta/models/{model}:generateContent"),
        &[
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/json".into()),
            ("User-Agent".into(), "AdiStudio/1.0.32 (+https://github.com/0xAstrophile/AdiStudio)".into()),
            ("x-goog-api-key".into(), key.to_string()),
        ],
        Some(body.as_bytes()),
    )
    .map_err(|e| human_net_error(&e))?;
    if resp.status != 200 {
        let detail = serde_json::from_slice::<serde_json::Value>(&resp.body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(|s| s.to_string()))
            .unwrap_or_default();
        let human = match resp.status {
            429 => "kuota/limit key habis",
            400 => "key tidak valid atau permintaan ditolak",
            401 | 403 => "key salah/dicabut atau API belum aktif",
            404 => "model tidak tersedia lagi",
            500..=599 => "server Gemini gangguan",
            _ => "Gemini menolak permintaan",
        };
        return Err(format!("HTTP {} {human} (model {model}): {}", resp.status, detail.chars().take(80).collect::<String>()));
    }
    if let Ok(mut g) = GEMINI_MODEL.lock() { *g = model.to_string(); }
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
        Ok(text)
    }
}

/// One Gemini reply with model fallback + connection retry:
/// 404 -> next model at once; network failure -> retry same model
/// with backoff (0.8/2/4 s), status visible in the panel; key
/// problems (400/401/403/429) return immediately for key rotation.
pub fn gemini_reply(key: &str, prompt: &str) -> Result<String, String> {
    gemini_reply_budget(key, prompt, 80, 220)
}
pub fn gemini_reply_budget(key: &str, prompt: &str, max_tokens: u32, max_chars: usize) -> Result<String, String> {
    let mut last_err = String::new();
    for (mi, model) in GEMINI_MODELS.iter().enumerate() {
        if mi > 0 {
            // 404/429/503/high-demand on one model: brief backoff,
            // then the next (lighter) model on the SAME key before
            // key rotation ever sees the failure.
            set_gemini_status(format!("Gemini {model} dicoba (model sebelumnya penuh/gangguan)…"));
            std::thread::sleep(std::time::Duration::from_millis(200 * mi as u64));
        } else {
            set_gemini_status(format!("Menghubungi Gemini ({model})…"));
        }
        for attempt in 0..3 {
            if attempt > 0 {
                set_gemini_status(format!(
                    "Koneksi ke Google gagal, mencoba ulang ({}/{}) model {model}…",
                    attempt + 1, 3
                ));
                std::thread::sleep(std::time::Duration::from_millis([300, 800, 2000][attempt - 1]));
            }
            match gemini_call_model(key, model, prompt, max_tokens) {
                Ok(r) => { set_gemini_status(String::new()); return Ok(trim_reply(&r, max_chars)); }
                Err(e) if model_fallback_worthy(&e) => { last_err = e; break; }
                Err(e) if e.starts_with("HTTP ") => {
                    set_gemini_status(String::new());
                    return Err(e); // bad key etc: key rotation
                }
                Err(e) => last_err = e,
            }
        }
    }
    set_gemini_status(String::new());
    Err(concise_gemini_error(&last_err))
}

/// 404 retired, 429 quota, 5xx/high-demand: another model may answer.
pub fn model_fallback_worthy(err: &str) -> bool {
    ["HTTP 404","HTTP 429","HTTP 500","HTTP 502","HTTP 503","HTTP 504"]
        .iter().any(|p| err.starts_with(p))
        || err.to_lowercase().contains("high demand")
}

/// One short human line for the panel, never raw Google soup.
pub fn concise_gemini_error(err: &str) -> String {
    if err.starts_with("HTTP 503") || err.to_lowercase().contains("high demand") {
        "Gemini lagi penuh (503), semua model+key sudah dicoba. Coba lagi sebentar lagi.".into()
    } else if err.starts_with("HTTP 429") {
        "Kuota Gemini habis di semua key/model. Tunggu reset atau tambah key.".into()
    } else if err.starts_with("HTTP 404") {
        "Model Gemini tidak tersedia, cadangan juga gagal.".into()
    } else if err.len() > 140 {
        format!("{}…", err.chars().take(140).collect::<String>())
    } else { err.to_string() }
}

/// True when a Gemini failure means "this key is done for now":
/// quota/limit (429), bad/revoked key (400/401/403), or a server
/// hiccup worth trying the next key for (5xx / network).
pub fn key_exhausted(err: &str) -> bool {
    err.starts_with("HTTP 429")
        || err.starts_with("HTTP 400")
        || err.starts_with("HTTP 401")
        || err.starts_with("HTTP 403")
        || err.starts_with("HTTP 5")
        || !err.starts_with("HTTP ")
}

/// Round-robin over the key list starting at `start`: each key is
/// tried at most once; a limited/exhausted key hands over to the
/// next one so the reply still happens. Returns (reply, key index
/// that answered). Pure over the call closure so it is unit-tested
/// without network.
pub fn try_keys_rotating<F>(keys: &[String], start: usize, mut call: F) -> Result<(String, usize), String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    if keys.is_empty() {
        return Err("tidak ada API key".into());
    }
    let mut last_err = String::new();
    for step in 0..keys.len() {
        let idx = (start + step) % keys.len();
        match call(&keys[idx]) {
            Ok(reply) => return Ok((reply, idx)),
            Err(e) => {
                let rotate = key_exhausted(&e);
                last_err = e;
                if !rotate {
                    break;
                }
            }
        }
    }
    Err(last_err)
}

static KEY_CURSOR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Reply via the stored key list with round-robin rotation: the
/// cursor advances past whichever key answered, and a key that hits
/// its limit is skipped automatically for the next key in line.
/// (reply, masked key that answered, key number, total keys) so the
/// panel can prove which key is actually in use, never the full key.
pub fn gemini_reply_rotating(prompt: &str) -> Result<(String, String, usize, usize), String> {
    gemini_reply_rotating_budget(prompt, 80, 220)
}
pub fn gemini_reply_rotating_budget(prompt: &str, max_tokens: u32, max_chars: usize) -> Result<(String, String, usize, usize), String> {
    let keys = load_gemini_keys();
    if keys.is_empty() {
        return Err("tidak ada API key".into());
    }
    let start = KEY_CURSOR.load(std::sync::atomic::Ordering::Relaxed) % keys.len();
    let (reply, used) = try_keys_rotating(&keys, start, |key| gemini_reply_budget(key, prompt, max_tokens, max_chars))
        .map_err(|e| concise_gemini_error(&e))?;
    KEY_CURSOR.store(used + 1, std::sync::atomic::Ordering::Relaxed);
    Ok((reply, masked_key(&keys[used]), used + 1, keys.len()))
}

/// Prove one key is alive with a tiny real generateContent call.
pub fn test_gemini_key(key: &str) -> Result<String, String> {
    gemini_reply(key, "Balas satu kata saja: siap")
}

#[cfg(test)]
mod tests {
    #[test]
    fn social_like_share_follow_thanks() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        for (kind, needle) in [("like", "tap-tap"), ("share", "bagikan"), ("follow", "follow")] {
            let ev = Event { gift_name: kind.into(), ..Event::new("Rina", "", Priority::Social) };
            let r = b.reply(&ev).unwrap();
            assert!(r.contains("Rina") && r.contains(needle), "{kind}: {r}");
        }
    }

    use super::*;
    #[test]
    fn queue_dedupes_websocket_and_dom_copies() {
        let mut q = Queue::new();
        // Same comment via websocket then DOM reader: answer once.
        assert!(q.push(Event::new("Rina", "halo bang", Priority::Comment), ""));
        assert!(!q.push(Event::new("Rina", "halo bang", Priority::Comment), ""));
        // Same gift twice (both paths): once. Combo coin change: new.
        let g = |coins| Event { gift_name: "Rose".into(), gift_coins: coins, ..Event::new("Rina", "sent Rose x1", Priority::Gift) };
        assert!(q.push(g(1), ""));
        assert!(!q.push(g(1), ""));
        // Share vs follow from same user are different events.
        let soc = |kind: &str| Event { gift_name: kind.into(), ..Event::new("Budi", "", Priority::Social) };
        assert!(q.push(soc("share"), ""));
        assert!(!q.push(soc("share"), ""));
        assert!(q.push(soc("follow"), ""));
        // Join twice: once.
        assert!(q.push(Event::new("Sari", "", Priority::NewViewer), ""));
        assert!(!q.push(Event::new("Sari", "", Priority::NewViewer), ""));
    }
    #[test]
    fn key_rotation_skips_limited_and_wraps() {
        let keys = vec!["k1".to_string(), "k2".to_string(), "k3".to_string()];
        // k1 limited (429), k2 answers.
        let (reply, used) = try_keys_rotating(&keys, 0, |k| {
            if k == "k1" { Err("HTTP 429 Gemini menolak".into()) } else { Ok(format!("dari {k}")) }
        }).unwrap();
        assert_eq!((reply.as_str(), used), ("dari k2", 1));
        // Round-robin start wraps around the end of the list.
        let (_, used) = try_keys_rotating(&keys, 2, |k| {
            if k == "k3" { Err("HTTP 403 Gemini menolak".into()) } else { Ok("ok".into()) }
        }).unwrap();
        assert_eq!(used, 0);
        // All limited: error surfaces, every key tried once.
        let mut tried = 0;
        let err = try_keys_rotating(&keys, 0, |_| { tried += 1; Err("HTTP 429 x".into()) }).unwrap_err();
        assert_eq!(tried, 3);
        assert!(err.starts_with("HTTP 429"));
        // Empty list is a clean error, not a panic.
        assert!(try_keys_rotating(&[], 0, |_| Ok("x".into())).is_err());
        // Key list cleaning: trim, drop empties and duplicates.
        assert_eq!(clean_keys(vec![" a ".into(), "".into(), "a".into(), "b".into()]),
                   vec!["a".to_string(), "b".to_string()]);
    }
    fn ev(user: &str, text: &str, p: Priority) -> Event {
        Event::new(user, text, p)
    }
    #[test]
    fn gemini_models_current_first_no_retired() {
        assert_eq!(GEMINI_MODELS[0], "gemini-2.5-flash-lite", "fastest model first for live latency");
        assert!(!GEMINI_MODELS.iter().any(|m| m.contains("2.0-flash")));
        assert!(human_net_error("os error 10060").contains("timeout"));
        assert!(human_net_error("DNS gagal").contains("DNS"));
        assert!(GEMINI_MODELS.iter().any(|m| m.contains("flash-lite")));
        assert!(model_fallback_worthy("HTTP 503 server Gemini gangguan"));
        assert!(model_fallback_worthy("HTTP 429 kuota"));
        assert!(!model_fallback_worthy("HTTP 403 key salah"));
        assert!(concise_gemini_error("HTTP 503 x high demand long").len() < 110);
    }
    #[test]
    fn template_mentions_viewer_and_filters_bad() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "game bola", "");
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
    #[test]
    fn queue_flood_aggregates_and_caps() {
        let mut q = Queue::new();
        for i in 0..60 {
            q.push(Event::new(&format!("user{i}"), "", Priority::NewViewer), "");
        }
        for i in 0..40 {
            let mut e = Event::new(&format!("liker{i}"), "", Priority::Social);
            e.gift_name = "like".into();
            q.push(e, "");
        }
        for i in 0..40 {
            q.push(Event::new(&format!("c{i}"), &format!("komentar nomor {i} halo"), Priority::Comment), "");
        }
        for i in 0..10 {
            let mut e = Event::new(&format!("g{i}"), "", Priority::Gift);
            e.gift_name = "Rose".into(); e.gift_coins = i + 1;
            q.push(e, "");
        }
        assert!(q.len() <= 12, "queue capped, len={}", q.len());
        assert_eq!(q.peek_priority(), Some(Priority::Gift));
        let first = q.pop().unwrap();
        assert_eq!(first.priority, Priority::Gift);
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
    fn manual_test_sentences_answered_on_topic_not_lag() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "game bola", "");
        for text in ["halo bang, lagi main apa?", "hallo bro lagi ngapain nih"] {
            let r = b.reply(&ev("Rina", text, Priority::Comment)).unwrap();
            assert!(r.contains("Rina"), "{r}");
            assert!(!r.contains("patah-patah"), "lagi must not match lag: {r}");
            assert!(
                r.contains("game bola") || r.contains("LIVE"),
                "activity answer expected: {r}"
            );
        }
        // Real lag complaint still gets the lag answer.
        let r = b
            .reply(&ev("Rina", "bang ini lag banget", Priority::Comment))
            .unwrap();
        assert!(r.contains("patah-patah"), "{r}");
        // Manual queue: same comment twice both accepted.
        let mut q = Queue::new();
        assert!(q
            .push_manual(ev("Rina", "halo bang, lagi main apa?", Priority::Comment), "")
            .is_ok());
        assert!(q
            .push_manual(ev("Rina", "halo bang, lagi main apa?", Priority::Comment), "")
            .is_ok());
        assert_eq!(
            q.push_manual(ev("Rina", "anjing", Priority::Comment), ""),
            Err("profanity")
        );
    }
    #[test]
    fn dom_fixture_comments_parse() {
        let payload = r#"{"url":"https://www.tiktok.com/@syauqiarjiu/live","nodes":12,"items":[
          {"user":"Rina","text":"halo bang, lagi main apa?"},
          {"user":"Budi","text":"mengirim Mawar"},
          {"user":"Sari","text":"joined the LIVE"}]}"#;
        let (events, stage) = parse_dom_payload(payload);
        assert_eq!(events.len(), 3, "{stage}");
        assert_eq!(events[0].priority, Priority::Comment);
        assert_eq!(events[1].priority, Priority::Gift);
        assert_eq!(events[2].priority, Priority::NewViewer);
        assert!(stage.contains("terhubung"), "{stage}");
        let (_, stage2) = parse_dom_payload(
            r#"{"url":"https://www.tiktok.com/@x","nodes":0,"items":[]}"#,
        );
        assert!(stage2.contains("bukan LIVE"), "{stage2}");
    }
    #[test]
    fn opening_greeting_and_donut_hype() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "game bola", "");
        let r = b.reply(&ev("", "__opening__", Priority::Idle)).unwrap();
        assert!(r.contains("Adi AI") && r.contains("selamat datang"), "{r}");
        let hype = b
            .reply(&Event {
                gift_name: "Donat".into(),
                ..ev("Sari", "", Priority::Gift)
            })
            .unwrap();
        assert!(hype.contains("HYPE") && hype.contains("Sari"), "{hype}");
    }
    #[test]
    fn karaoke_chunks_advance_with_progress() {
        let cap = "Halo Rina host lagi jalanin LIVE-nya aku nemenin";
        assert_eq!(karaoke_chunk(cap, 0.0), "Halo Rina host");
        assert_eq!(karaoke_chunk(cap, 0.5), "lagi jalanin LIVE-nya");
        assert_eq!(karaoke_chunk(cap, 1.0), "aku nemenin");
        assert_eq!(karaoke_chunk("", 0.5), "");
        assert_eq!(head_color("orange"), [255, 122, 61]);
        assert_eq!(head_color("blue"), [86, 178, 255]);
        assert_eq!(head_color("???"), [255, 122, 61]);
    }
    #[test]
    fn mouth_closes_between_syllables_and_breaths() {
        assert_eq!(mouth_level_at(0.0), 0.0);
        assert!(mouth_level_at(0.11) > 0.4);
        assert_eq!(mouth_level_at(1.3), 0.0); // breath pause
        let closed = (0..140).filter(|i| mouth_level_at(*i as f32 * 0.01) < 0.05).count();
        assert!(closed > 25, "mouth must close often, closed={closed}");
    }
    #[test]
    fn gift_effect_tiers() {
        assert_eq!(gift_effect_for("Rose", 1), "rose");
        assert_eq!(gift_effect_for("Finger Heart", 5), "heart");
        assert_eq!(gift_effect_for("Doughnut", 30), "donut");
        assert_eq!(gift_effect_for("Galaxy", 1000), "crown");
        assert_eq!(gift_effect_for("Paper Crane", 99), "rose");
        assert_eq!(gift_effect_for("Paper Crane", 100), "plasma");
    }
    #[test]
    fn peramal_commands_after_gift_persona() {
        let mut b = Brain::new(Persona::Peramal, "Adi AI", "", "");
        let r = b.reply(&ev("Sari", "!khodam", Priority::Comment)).unwrap();
        assert!(r.contains("Sari") && r.contains("hiburan"));
    }
    #[test]
    fn persona_prompt_short_bounded_context() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "game bola", "");
        assert!(b.persona_text.contains("Host LIVE"));
        b.set_persona_text("Host kocak yang suka pantun.");
        let comment_ev = ev("Rina", "halo bang lagi main apa?", Priority::Comment);
        let p = b.gemini_prompt(&comment_ev);
        assert!(p.contains("Host kocak yang suka pantun."), "{p}");
        assert!(p.contains("MAKSIMAL 2 kalimat pendek dan 220 karakter"), "{p}");
        assert!(!p.contains("Konteks singkat"), "no history yet: {p}");
        // History is bounded to CONTEXT_TURNS and truncated.
        for i in 0..20 {
            b.remember(&ev(&format!("user{i}"), &"x".repeat(300), Priority::Comment),
                       &"y".repeat(300));
        }
        assert_eq!(b.history_len(), CONTEXT_TURNS);
        let p = b.gemini_prompt(&comment_ev);
        assert!(p.contains("8 giliran terakhir"), "{p}");
        assert!(p.contains("user19") && !p.contains("user0:"), "{p}");
        assert!(p.chars().count() < 2600, "prompt bounded: {}", p.chars().count());
        // Budgets: social shorter than comment, opening longest.
        assert!(Brain::reply_budget(&ev("a", "", Priority::Social)).1
            < Brain::reply_budget(&comment_ev).1);
        assert_eq!(Brain::reply_budget(&ev("", "__opening__", Priority::Idle)).0, 3);
        // trim_reply enforces spoken length at sentence boundary.
        let long = format!("{} {}", "Kalimat pertama yang cukup panjang sekali. ".repeat(3),
                           "terus ngomong tanpa henti ".repeat(30));
        let t = trim_reply(&long, 220);
        assert!(t.chars().count() <= 220 && t.ends_with('.'), "{t}");
        assert_eq!(trim_reply("**halo**  Rina", 220), "halo Rina");
        // Empty persona text restores the default.
        b.set_persona_text("  ");
        assert_eq!(b.persona_text, DEFAULT_PERSONA_TEXT);
    }

}

/// JS evaluated in the isolated LIVE page. Robust extraction:
/// chat rows are found via profile anchors (/@user) and chat-ish
/// containers; each row's innerText lines become {user, text}.
/// Returns JSON {url, nodes, items:[{user,text}]} for diagnostics.
pub const DOM_JS: &str = r#"(()=>{const items=[];const seen=new Set();let nodes=0;
 const push=(user,text,avatar)=>{user=(user||'').trim().replace(/^@/,'');text=(text||'').trim();
   if(!user||!text||user.length>40||text.length>220)return;
   const k=user+'|'+text;if(seen.has(k))return;seen.add(k);items.push({user,text,avatar:avatar||''});};
 const parseBlock=(t,avatar)=>{const lines=t.split('\n').map(s=>s.trim()).filter(Boolean);
   if(lines.length>=2){push(lines[0],lines.slice(1).join(' '),avatar);return;}
   const m=t.match(/^([^:]{2,30}):\s*(.+)$/);if(m)push(m[1],m[2],avatar);};
 const avatarOf=(el)=>{let n=el;for(let i=0;i<5&&n;i++){const img=n.querySelector&&n.querySelector('img[src*="avatar"],img[src*="tiktokcdn"],img');if(img&&img.src)return img.src;n=n.parentElement;}return '';};
 document.querySelectorAll('a[href*="/@"]').forEach(a=>{nodes++;
   let el=a;for(let i=0;i<5&&el;i++){const t=(el.innerText||'').trim();
     if(t&&t.length<260&&t.includes('\n')){parseBlock(t,avatarOf(el));break;}el=el.parentElement;}});
 document.querySelectorAll('[data-e2e*="chat"],[data-e2e*="comment"],[class*="Chat"],[class*="chat"]').forEach(n=>{nodes++;
   const t=(n.innerText||'').trim();if(t&&t.length<260)parseBlock(t,avatarOf(n));});
 return JSON.stringify({url:location.href,nodes,items:items.slice(-40)});})()"#;

/// Parse DOM_JS payload into events + diagnostic stage string.
pub fn parse_dom_payload(payload: &str) -> (Vec<Event>, String) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return (Vec::new(), "payload DOM tidak terbaca".into());
    };
    let url = v["url"].as_str().unwrap_or("");
    let nodes = v["nodes"].as_u64().unwrap_or(0);
    let mut events = Vec::new();
    if let Some(items) = v["items"].as_array() {
        for item in items {
            let user = item["user"].as_str().unwrap_or("").trim().to_string();
            let text = item["text"].as_str().unwrap_or("").trim().to_string();
            if user.is_empty() || text.is_empty() {
                continue;
            }
            let lower = text.to_ascii_lowercase();
            let (priority, gift_name) =
                if has_any_word(&lower, &["sent", "mengirim", "gift"]) {
                    (Priority::Gift, text.clone())
                } else if has_any_word(&lower, &["joined", "bergabung"]) {
                    (Priority::NewViewer, String::new())
                } else {
                    (Priority::Comment, String::new())
                };
            events.push(Event { avatar_url: item["avatar"].as_str().unwrap_or("").trim().to_string(), ..Event { user, text, priority, gift_name, avatar_url: String::new(), gift_coins: 0, preread: false } });
        }
    }
    let stage = if !url.contains("/live") {
        format!("halaman bukan LIVE ({url}) - menunggu room live terbuka")
    } else if nodes == 0 {
        "halaman LIVE terbuka, tapi elemen chat tidak ditemukan di DOM".into()
    } else if events.is_empty() {
        format!("halaman LIVE terbuka, {nodes} elemen chat, belum ada komentar terbaca")
    } else {
        format!("terhubung: {} komentar terbaca dari halaman LIVE", events.len())
    };
    (events, stage)
}

/// Ximena's own AI-host head page (`ai-host-manusia.html`, her
/// improved version with voice picker + text box), embedded verbatim
/// and rendered as the Adi AI stage via the isolated browser
/// (Browser Source CDP screencast). The head look is hers, not a
/// re-render: AdiStudio only hides the page controls and drives
/// mouth level / colour / gift reaction through the minimal bridge
/// below. Face Cap head model by bannaflak (three.js examples, MIT;
/// see THIRD_PARTY_NOTICES.md).
pub const HEAD_HTML: &str = include_str!("../assets/ai-host-manusia.html");

/// Minimal bridge appended to her page at runtime (her file on disk
/// stays byte-identical). Hides the colour/voice/text controls from
/// the stream and exposes `window.__adiSet(level, hex, gift)`:
/// AdiStudio feeds the real TTS speech level, the panel colour, and
/// gift reactions. Mouth motion reuses her own analyser path
/// (`analis`/`sampel`), so jaw/funnel move exactly as in her file.
pub const HEAD_BRIDGE_JS: &str = r#"
<script>
(function(){
  var st=document.createElement('style');
  st.textContent='#c,#suara,#teks{display:none!important}';
  document.documentElement.appendChild(st);
  ['c','suara','teks'].forEach(function(id){var e=document.getElementById(id); if(e)e.hidden=true;});
  window.__adiLevel=0; window.__adiColor='';
  try{
    otomatis=false; ngomong=false; tahan=false;
    sampel=new Uint8Array(512);
    analis={fftSize:512,getByteTimeDomainData:function(a){
      var lv=Math.max(0,Math.min(1,window.__adiLevel||0));
      var t=performance.now()/1000;
      for(var i=0;i<a.length;i++){
        var v=Math.sin(i*0.55+t*22)*0.7+Math.sin(i*0.23-t*31)*0.3;
        a[i]=128+Math.round(v*lv*72);
      }
    }};
  }catch(e){}
  window.__adiSet=function(level,hex,gift){
    window.__adiLevel=level;
    if(hex&&hex!==window.__adiColor){window.__adiColor=hex; try{warnai(hex);}catch(e){}}
    if(gift&&!window.__adiGift){try{aksi='senang'; mulai=performance.now();}catch(e){}} window.__adiGift=!!gift;
  };
})();
</script>
"#;

/// Her page + bridge, written to a temp file for the browser source.
pub fn head_page_html() -> String {
    let mut html = String::with_capacity(HEAD_HTML.len() + HEAD_BRIDGE_JS.len());
    if let Some(pos) = HEAD_HTML.rfind("</body>") {
        html.push_str(&HEAD_HTML[..pos]);
        html.push_str(HEAD_BRIDGE_JS);
        html.push_str(&HEAD_HTML[pos..]);
    } else {
        html.push_str(HEAD_HTML);
        html.push_str(HEAD_BRIDGE_JS);
    }
    html
}

/// JS expression the browser thread evaluates ~10x/s to drive her
/// head from AdiStudio state: TTS level, panel colour, gift burst.
pub fn head_live_eval() -> String {
    let hud = hud();
    let c = head_color(&hud.color);
    format!(
        "window.__adiSet&&window.__adiSet({:.3},'#{:02x}{:02x}{:02x}',{})",
        hud.level().clamp(0.0, 1.0),
        c[0],
        c[1],
        c[2],
        if hud.gift_active() { "true" } else { "false" }
    )
}
