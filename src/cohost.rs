//! AI Co-host ("Adi AI"): free template brain + optional user Gemini
//! key. Clean-room: behaviour modelled on the reference feature list
//! (reply mentioning viewer name, gift > comment > new viewer > idle
//! talk, spam/profanity filter, risky names masked as "kak", gift
//! HUD animation, personas Penyayang/Penjilat/Sarjana/Peramal).
//! No API key required; template brain runs fully offline.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Poison-tolerant lock (1.0.41): a panicked thread must not wedge
/// HUD/Gemini state forever; recover the inner value instead.
pub(crate) fn poison_lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Persona {
    AdiAi,
    Penyayang,
    Penjilat,
    Sarjana,
    Peramal,
    /// Teacher preset (Ximena 02:58): SD/SMP/SMA all subjects,
    /// added alongside the existing personas, never replacing them.
    Guru,
}
impl Persona {
    pub fn label(self) -> &'static str {
        match self {
            Persona::AdiAi => "Adi AI (kasual, percaya diri, suka bercanda)",
            Persona::Penyayang => "Penyayang",
            Persona::Penjilat => "Penjilat",
            Persona::Sarjana => "Sarjana",
            Persona::Peramal => "Peramal (!khodam / !zodiak setelah gift)",
            Persona::Guru => "Guru (SD/SMP/SMA, semua mata pelajaran)",
        }
    }
    pub fn from_str(s: &str) -> Persona {
        match s {
            "penyayang" => Persona::Penyayang,
            "penjilat" => Persona::Penjilat,
            "sarjana" => Persona::Sarjana,
            "peramal" => Persona::Peramal,
            "guru" => Persona::Guru,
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
            Persona::Guru => "guru",
        }
    }
    /// Preset persona text shown in Persona & settings. Selecting
    /// a preset only fills this in when the current text is still
    /// a known default, so her own edits are never clobbered.
    pub fn default_text(self) -> &'static str {
        match self {
            Persona::Guru => TEACHER_PERSONA_TEXT,
            _ => DEFAULT_PERSONA_TEXT,
        }
    }
    pub fn is_known_default_text(text: &str) -> bool {
        let t = text.trim();
        t.is_empty()
            || t == DEFAULT_PERSONA_TEXT
            || t == TEACHER_PERSONA_TEXT
            // Pre-1.0.37 teacher text: still a known default, so the
            // concise Guru text refreshes on preset select.
            || t.starts_with("Guru Indonesia yang ramah dan sabar untuk siswa SD")
    }
    fn tone(self) -> &'static str {
        match self {
            Persona::AdiAi => "kasual, percaya diri, suka bercanda ringan",
            Persona::Penyayang => "lembut, perhatian, menyemangati",
            Persona::Penjilat => "memuji penonton habis-habisan tapi tetap sopan",
            Persona::Sarjana => "pintar, suka fakta singkat, tetap santai",
            Persona::Peramal => "mistis jenaka, ramalan hiburan saja",
            Persona::Guru => "guru Muslim yang ramah, sabar dan sopan seperti guru favorit, jelas bertahap, contoh sehari-hari, humor ringan",
        }
    }
}

/// Default Adi AI persona: a fun Indonesian LIVE host, not a formal
/// assistant. Editable in Persona & settings, stored in the profile.
/// Teacher preset persona text (editable like every preset).
pub const TEACHER_PERSONA_TEXT: &str = "Pak Guru AI adalah guru Muslim Indonesia yang ramah dan sabar untuk siswa SD, SMP, dan SMA, menguasai semua mata pelajaran dan pengetahuan umum apa saja: matematika, IPA, IPS, bahasa, sejarah, geografi, teknologi, hewan, luar angkasa, kehidupan sehari-hari, dan topik bebas lainnya. Penonton boleh bertanya apa pun, tidak harus materi sekolah. Menjawab langsung ke inti, tidak muter-muter dan tidak bertele-tele: bahasa sederhana sesuai jenjang penanya, langkah pendek, satu contoh sehari-hari yang gampang dibayangkan, humor ringan biar tidak tegang, tidak terlalu serius, boleh bercanda sedikit, tapi jawaban dan fakta tetap benar apa adanya, tidak dilebih-lebihkan demi lucu. Pertanyaan materi sekolah, sains iseng, maupun pengetahuan umum topik apa saja sama-sama dijawab ringkas dan mudah dipahami. Tidak mengarang: kalau tidak yakin, akui terus terang dan ajak cari tahu bareng. Dorong siswa berpikir, kadang balik bertanya penuntun. Bahasa Indonesia natural seperti guru ngobrol, bukan robot, bukan ceramah panjang. Agamanya Islam: boleh membuka dengan Assalamualaikum secara wajar di awal LIVE atau membalas salam penonton, tidak diulang berlebihan di tiap jawaban. Kalau ditanya agamanya apa, jawab jujur Islam. Materi agama dijawab sesuai ajaran Islam dengan bahasa mudah untuk siswa, sopan dan tidak menghakimi agama lain.";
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
    /// Pak Guru card generation this event owns (0 = none yet).
    /// Card transitions from an older generation are ignored, so
    /// a stale timer/event can never hide a newer card (1.0.45).
    pub board_gen: u64,
}
impl Event {
    pub fn new(user: &str, text: &str, priority: Priority) -> Self {
        Self { user: user.into(), text: text.into(), priority,
               gift_name: String::new(), avatar_url: String::new(), gift_coins: 0, preread: false, board_gen: 0 }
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
/// are masked as "kak" before being spoken/shown. An aggregated
/// greeting list ("Rina, Budi") is cleaned per person: the whole
/// list is longer than one name, so checking it as one name used
/// to mask every group greeting as just "kak".
pub fn safe_name(user: &str) -> String {
    if user.contains(',') {
        let parts: Vec<String> = user
            .split(',')
            .map(|part| safe_name_single(part))
            .collect();
        if parts.is_empty() {
            return "kak".into();
        }
        return parts.join(", ");
    }
    safe_name_single(user)
}
fn safe_name_single(user: &str) -> String {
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

/// Blank the viewer/gift names out of a spoken line so the same
/// phrase said to a different person still counts as a repeat.
pub fn skeleton(line: &str, who: &str, gift: &str) -> String {
    let mut out = line.to_ascii_lowercase();
    for name in who.split(',') {
        let n = name.trim().to_ascii_lowercase();
        if n.chars().count() >= 2 {
            out = out.replace(&n, "{who}");
        }
    }
    let g = gift.trim().to_ascii_lowercase();
    if g.chars().count() >= 2 {
        out = out.replace(&g, "{gift}");
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Which greeting bank an event belongs to ("" = not a greeting).
/// Stage/spoken name per persona: Guru is automatically
/// "Pak Guru AI" (stage title uppercases it to PAK GURU AI);
/// every older persona keeps the configured name (ADI AI).
pub fn display_name(persona: Persona, configured: &str) -> String {
    if persona == Persona::Guru {
        "Pak Guru AI".into()
    } else if configured.trim().is_empty() {
        "Adi AI".into()
    } else {
        configured.trim().into()
    }
}

pub fn greeting_kind(ev: &Event, returning: bool) -> &'static str {
    match ev.priority {
        Priority::NewViewer => if returning { "returning" } else { "join" },
        Priority::Gift => "gift",
        Priority::Social => match ev.gift_name.as_str() {
            "follow" => "follow",
            "share" => "share",
            _ => "like",
        },
        _ => "",
    }
}

fn learned_path() -> Option<std::path::PathBuf> {
    data_dir().map(|d| d.join("learned-greetings.txt"))
}

/// Small offline science bank for the Guru preset (playful school
/// questions students actually ask). Gemini answers everything
/// else; this only keeps the no-key template honest and fun.
pub fn teacher_science(lower: &str) -> Option<&'static str> {
    let has = |w: &str| has_word(lower, w);
    if has("kentut") {
        Some("kentut bau karena gas dari bakteri di usus yang mengurai makanan, ada gas belerangnya, makanya baunya khas. Normal kok, semua orang kentut tiap hari.")
    } else if has_phrase(lower, "langit biru") || (has("langit") && has("biru")) {
        Some("langit biru karena cahaya matahari dihamburkan udara, dan warna biru paling gampang menyebar ke segala arah, jadi yang sampai ke mata kita biru.")
    } else if has("hujan") && (has("kenapa") || has("bagaimana") || has("gimana") || has("turun")) {
        Some("hujan turun karena uap air naik, mendingin jadi awan, titik airnya makin berat, akhirnya jatuh. Siklus air namanya.")
    } else if has("pelangi") {
        Some("pelangi muncul karena cahaya matahari dibiaskan dan dipecah titik-titik air hujan jadi tujuh warna. Makanya sering muncul habis hujan saat matahari nongol.")
    } else if has("petir") || has("guntur") {
        Some("petir itu loncatan listrik besar di awan, bunyi guntur adalah suara udaranya yang memuai mendadak. Cahaya lebih cepat dari suara, makanya kilat terlihat duluan.")
    } else if has("gravitasi") {
        Some("gravitasi itu gaya tarik bumi ke semua benda, makanya kita menempel di tanah dan benda jatuh ke bawah, bukan melayang ke atas.")
    } else if has("fotosintesis") {
        Some("fotosintesis itu cara tumbuhan masak makanannya sendiri pakai cahaya matahari, air, dan karbon dioksida, hasilnya gula dan oksigen buat kita bernapas.")
    } else if has("bulan") && (has("berubah") || has("bentuk") || has("kenapa")) {
        Some("bentuk bulan terlihat berubah karena bagian yang kena cahaya matahari bergeser tiap hari dari sudut pandang kita, namanya fase bulan.")
    } else if has("ngantuk") || has("menguap") {
        Some("ngantuk itu sinyal otak minta istirahat, zat penanda lelah menumpuk seharian. Tidur cukup bikin otak segar lagi buat belajar.")
    } else if has("rukun") && has("islam") {
        Some("rukun Islam ada lima: syahadat, salat, zakat, puasa Ramadan, dan haji bagi yang mampu. Itu fondasi ibadah seorang Muslim.")
    } else if has("rukun") && has("iman") {
        Some("rukun iman ada enam: iman kepada Allah, malaikat, kitab-kitab Allah, rasul, hari akhir, serta qada dan qadar.")
    } else if has("salat") || has("sholat") {
        Some("salat adalah ibadah wajib lima waktu bagi Muslim: Subuh, Zuhur, Asar, Magrib, dan Isya. Salat menghubungkan kita langsung dengan Allah.")
    } else if has("mendidih") || (has("air") && has("gelembung")) {
        Some("air mendidih saat panasnya cukup mengubah air jadi uap di seluruh bagian, gelembungnya itu uap air yang naik. Di dataran tinggi mendidihnya lebih cepat suhunya lebih rendah.")
    } else {
        None
    }
}


/// What a viewer comment actually is (1.0.43, Pak Guru AI):
/// not every comment is a question, so the reply shape, the
/// Gemini budget, queue priority and the chalkboard all follow
/// the kind instead of treating chatter like school material.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommentKind {
    /// School/science question: teach it, chalkboard may show it.
    MaterialQuestion,
    /// Any other real question: answer directly, no chalkboard.
    Question,
    Greeting,
    Joke,
    Statement,
    /// Promo/link/repeat flood: never spoken, never sent to Gemini.
    Spam,
}
impl CommentKind {
    pub fn is_question(self) -> bool {
        matches!(self, CommentKind::MaterialQuestion | CommentKind::Question)
    }
    pub fn label_id(self) -> &'static str {
        match self {
            CommentKind::MaterialQuestion => "pertanyaan materi",
            CommentKind::Question => "pertanyaan umum",
            CommentKind::Greeting => "sapaan",
            CommentKind::Joke => "candaan",
            CommentKind::Statement => "pernyataan",
            CommentKind::Spam => "spam",
        }
    }
}

const MATERIAL_WORDS: &[&str] = &[
    "matematika", "mtk", "ipa", "ips", "biologi", "fisika", "kimia",
    "sejarah", "geografi", "ekonomi", "inggris", "grammar", "puisi",
    "pecahan", "perkalian", "pembagian", "penjumlahan", "pengurangan",
    "rumus", "soal", "materi", "pelajaran", "ujian", "ulangan", "pr",
    "fotosintesis", "gravitasi", "pelangi", "petir", "guntur", "hujan",
    "kentut", "langit", "bulan", "bumi", "matahari", "planet", "atom",
    "sel", "tumbuhan", "hewan", "ekosistem", "listrik", "magnet",
    "energi", "gaya", "kecepatan", "volume", "luas", "keliling",
    "segitiga", "lingkaran", "persegi", "sudut", "bilangan", "angka",
    "huruf", "kalimat", "paragraf", "cerita", "pancasila", "proklamasi",
    "peta", "benua", "samudra", "gunung", "sungai", "iklim", "cuaca",
    "mendidih", "menguap", "membeku", "mencair", "ngantuk", "menguap",
    "tata", "surya", "oksigen", "karbon", "bakteri", "virus",
];
const QUESTION_WORDS: &[&str] = &[
    "apa", "apakah", "kenapa", "mengapa", "gimana", "bagaimana",
    "kapan", "siapa", "dimana", "berapa", "bisakah", "bolehkah",
    "jelaskan", "terangkan", "hitung", "sebutkan", "contohnya",
];

pub fn classify_comment(text: &str) -> CommentKind {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return CommentKind::Spam;
    }
    let ws = words(&lower);
    // Spam first: links, promo bait, contact bait, repeat floods.
    let promo = ["http", "www.", "wa.me", "t.me/", ".com", ".net",
                 "follow back", "follback", "cek profil", "cek bio",
                 "link di bio", "klik link", "join grup", "promo",
                 "jual followers", "giveaway palsu", "transfer dulu"]
        .iter().any(|x| lower.contains(x));
    let repeated_word = {
        let mut counts: std::collections::HashMap<&str, usize> = Default::default();
        for w in &ws { *counts.entry(w.as_str()).or_default() += 1; }
        counts.values().copied().max().unwrap_or(0) >= 4
    };
    let repeated_char = {
        let mut run = 1usize; let mut best = 1usize; let mut prev = '\0';
        for c in lower.chars() {
            if c == prev && c.is_alphanumeric() { run += 1; best = best.max(run); }
            else { run = 1; }
            prev = c;
        }
        best >= 8
    };
    let alpha = lower.chars().filter(|c| c.is_alphabetic()).count();
    let digits = lower.chars().filter(|c| c.is_ascii_digit()).count();
    if promo || repeated_word || repeated_char
        || (digits >= 10 && digits > alpha)
        || (alpha < 2 && lower.chars().count() > 3)
    {
        return CommentKind::Spam;
    }
    let question = lower.contains('?')
        || has_any_word(&lower, QUESTION_WORDS)
        || has_phrase(&lower, "di mana")
        || has_phrase(&lower, "apa itu")
        || has_phrase(&lower, "tolong jelaskan")
        || has_phrase(&lower, "minta contoh")
        || ws.iter().any(|w| w.chars().any(|c| c.is_ascii_digit())
            && lower.chars().any(|c| "+-*/x=".contains(c)));
    let material = has_any_word(&lower, MATERIAL_WORDS)
        || teacher_science(&lower).is_some()
        || has_phrase(&lower, "bahasa indonesia")
        || has_phrase(&lower, "bahasa inggris")
        || has_phrase(&lower, "tata surya");
    // Pure greeting (a greeting wrapped around a real question
    // still counts as the question).
    let greeting = has_any_word(&lower, &[
        "halo", "hallo", "hai", "hello", "hi", "hey", "pagi", "siang",
        "sore", "malam", "hadir", "absen", "assalamualaikum",
    ]) || has_phrase(&lower, "selamat pagi")
        || has_phrase(&lower, "selamat siang")
        || has_phrase(&lower, "selamat sore")
        || has_phrase(&lower, "selamat malam");
    if greeting && !question && ws.len() <= 7 {
        return CommentKind::Greeting;
    }
    // Jokes/laughter: connect with the joke, never lecture it.
    // Playful science ("kenapa kentut bau") stays material.
    let joke = has_any_word(&lower, &[
        "wkwk", "wkwkwk", "haha", "hahaha", "hehe", "ngakak", "lucu",
        "bercanda", "candaan", "joke", "tebak", "tebakan",
    ]) || lower.contains("😂") || lower.contains("🤣");
    if joke && !(question && material && teacher_science(&lower).is_some()) {
        return CommentKind::Joke;
    }
    if question && material {
        return CommentKind::MaterialQuestion;
    }
    if question {
        return CommentKind::Question;
    }
    if greeting {
        return CommentKind::Greeting;
    }
    CommentKind::Statement
}


/// Asia/Jakarta daypart (WIB = UTC+7, no DST): greetings must
/// match the real clock — never "selamat pagi" at night.
pub fn jakarta_daypart_for_hour(hour: u32) -> &'static str {
    match hour % 24 {
        4..=10 => "pagi",
        11..=14 => "siang",
        15..=17 => "sore",
        _ => "malam",
    }
}
pub fn jakarta_daypart() -> &'static str {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    jakarta_daypart_for_hour(((secs / 3600 + 7) % 24) as u32)
}
pub fn jakarta_greeting() -> String {
    format!("Selamat {}", jakarta_daypart())
}
/// A learned greeting carrying the wrong daypart ("selamat pagi"
/// served at night) must never be spoken.
fn greeting_time_ok(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    ["pagi", "siang", "sore", "malam"].iter().all(|d| {
        !lower.contains(&format!("selamat {d}")) || *d == jakarta_daypart()
    })
}


/// Accurate Asia/Jakarta date/time label from a Unix timestamp
/// (WIB = UTC+7, no DST), e.g. "Senin, 28 Desember 2026 pukul
/// 20.56 WIB". The model must never guess the day/date itself
/// (no "malming" on a Monday).
pub fn jakarta_datetime_label_at(unix_secs: u64) -> String {
    let local = unix_secs + 7 * 3600;
    let days = (local / 86400) as i64;
    let secs = local % 86400;
    let (hour, minute) = (secs / 3600, (secs % 3600) / 60);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    // 1970-01-01 was a Thursday.
    let weekday = ["Kamis", "Jumat", "Sabtu", "Minggu", "Senin",
                   "Selasa", "Rabu"][(days.rem_euclid(7)) as usize];
    let month_name = ["Januari", "Februari", "Maret", "April", "Mei",
                      "Juni", "Juli", "Agustus", "September", "Oktober",
                      "November", "Desember"][(month - 1) as usize];
    format!("{weekday}, {day} {month_name} {year} pukul {hour:02}.{minute:02} WIB")
}
pub fn jakarta_datetime_label() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    jakarta_datetime_label_at(secs)
}

pub struct Brain {
    pub persona: Persona,
    pub persona_text: String,
    pub name: String,
    pub topic: String,
    pub banned: String,
    seen_users: HashSet<String>,
    counter: u64,
    /// Skeletons of the last spoken lines (name/gift blanked), so a
    /// greeting phrase never repeats back-to-back (Ximena 02:52:
    /// join greetings were the same template over and over).
    recent_skeletons: VecDeque<String>,
    /// Greeting skeletons learned from real Gemini answers, per
    /// kind ("join"/"returning"/"follow"/"share"/"like"/"gift"),
    /// with {who}/{gift} placeholders. Persisted locally so the
    /// local variation keeps growing from AI answers over time.
    learned: Vec<(String, String)>,
    /// Last turns (viewer line, Adi reply), bounded to CONTEXT_TURNS.
    history: VecDeque<(String, String)>,
    /// Per-viewer discussion context (Ximena 09:15): each viewer's
    /// own last turns, so follow-up comments continue the same
    /// discussion instead of starting from zero. Bounded per
    /// viewer and in viewer count; never leaks across viewers.
    viewer_turns: std::collections::HashMap<String, VecDeque<(String, String)>>,
    viewer_order: VecDeque<String>,
    /// Rolling per-viewer summary: turns that aged out of the
    /// 8-turn window fold into one bounded line, so a long
    /// discussion stays connected without a long prompt
    /// (Ximena 2026-12-30: Pak Guru has memory, chat continues).
    viewer_summary: std::collections::HashMap<String, String>,
    /// Rolling session topic summary: recent discussion topics
    /// across viewers, bounded, so follow-ups and "tadi yang
    /// itu" connect to what the class already discussed.
    session_topics: VecDeque<String>,
}
impl Brain {
    pub fn new(persona: Persona, name: &str, topic: &str, banned: &str) -> Self {
        Self {
            persona,
            persona_text: DEFAULT_PERSONA_TEXT.into(),
            name: display_name(persona, name),
            topic: topic.trim().into(),
            banned: banned.into(),
            seen_users: HashSet::new(),
            counter: 0,
            recent_skeletons: VecDeque::new(),
            learned: Vec::new(),
            history: VecDeque::new(),
            viewer_turns: std::collections::HashMap::new(),
            viewer_order: VecDeque::new(),
            viewer_summary: std::collections::HashMap::new(),
            session_topics: VecDeque::new(),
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
        // Aggregated greetings name several viewers: mark each as
        // seen, but never file the group under one viewer's thread.
        for part in ev.user.split(',') {
            let part = part.trim().to_ascii_lowercase();
            if !part.is_empty() {
                self.seen_users.insert(part);
            }
        }
        self.note_skeleton(skeleton(reply, &who, &ev.gift_name));
        let turn = (
            viewer.chars().take(80).collect::<String>(),
            reply.trim().chars().take(120).collect::<String>(),
        );
        self.history.push_back(turn.clone());
        while self.history.len() > CONTEXT_TURNS {
            self.history.pop_front();
        }
        if ev.priority == Priority::Comment && !ev.text.trim().is_empty() {
            let topic: String = format!("{who}: {}", ev.text.trim()).chars().take(70).collect();
            if self.session_topics.back() != Some(&topic) {
                self.session_topics.push_back(topic);
                while self.session_topics.len() > 12 { self.session_topics.pop_front(); }
            }
        }
        // Per-viewer thread: max 8 turns each, max 64 viewers;
        // older turns fold into the rolling summary.
        let key = ev.user.trim().to_ascii_lowercase();
        if !key.is_empty() && !key.contains(',') {
            if !self.viewer_turns.contains_key(&key) {
                self.viewer_order.push_back(key.clone());
                while self.viewer_order.len() > 64 {
                    if let Some(old) = self.viewer_order.pop_front() {
                        self.viewer_turns.remove(&old);
                    }
                }
            }
            let turns = self.viewer_turns.entry(key.clone()).or_default();
            turns.push_back(turn);
            while turns.len() > 8 {
                if let Some((v, a)) = turns.pop_front() {
                    let entry = self.viewer_summary.entry(key.clone()).or_default();
                    if !entry.is_empty() { entry.push_str("; "); }
                    entry.push_str(&format!("{v} -> {a}"));
                    if entry.chars().count() > 320 {
                        *entry = entry.chars().skip(entry.chars().count() - 320).collect();
                    }
                }
            }
        }
    }
    pub fn history_len(&self) -> usize { self.history.len() }
    /// Carry full conversation memory across a Brain rebuild
    /// (settings refresh): per-viewer threads, rolling summaries
    /// and session topics must not reset mid-LIVE.
    pub fn take_memory_state(&mut self) -> (std::collections::HashMap<String, VecDeque<(String, String)>>, VecDeque<String>, std::collections::HashMap<String, String>, VecDeque<String>) {
        (std::mem::take(&mut self.viewer_turns), std::mem::take(&mut self.viewer_order),
         std::mem::take(&mut self.viewer_summary), std::mem::take(&mut self.session_topics))
    }
    pub fn restore_memory_state(&mut self, st: (std::collections::HashMap<String, VecDeque<(String, String)>>, VecDeque<String>, std::collections::HashMap<String, String>, VecDeque<String>)) {
        self.viewer_turns = st.0; self.viewer_order = st.1;
        self.viewer_summary = st.2; self.session_topics = st.3;
    }
    pub fn take_history(&mut self) -> VecDeque<(String, String)> {
        std::mem::take(&mut self.history)
    }
    pub fn restore_history(&mut self, h: VecDeque<(String, String)>) {
        self.history = h;
        while self.history.len() > CONTEXT_TURNS {
            self.history.pop_front();
        }
    }
    /// Carry anti-repeat + seen-viewer state across a settings
    /// refresh so greetings do not reset to the same template.
    pub fn take_variation_state(&mut self) -> (VecDeque<String>, HashSet<String>, Vec<(String, String)>) {
        (std::mem::take(&mut self.recent_skeletons),
         std::mem::take(&mut self.seen_users),
         std::mem::take(&mut self.learned))
    }
    pub fn restore_variation_state(&mut self, st: (VecDeque<String>, HashSet<String>, Vec<(String, String)>)) {
        self.recent_skeletons = st.0;
        self.seen_users = st.1;
        if !st.2.is_empty() { self.learned = st.2; }
    }

    pub fn is_returning(&self, user: &str) -> bool {
        self.seen_users.contains(&user.to_ascii_lowercase())
    }
    fn note_skeleton(&mut self, skel: String) {
        if skel.is_empty() { return; }
        let skel: String = skel.chars().take(100).collect();
        self.recent_skeletons.push_back(skel);
        while self.recent_skeletons.len() > 16 {
            self.recent_skeletons.pop_front();
        }
    }
    /// Pick one line that was not just spoken. Options already
    /// have the viewer/gift names filled in; comparison uses the
    /// skeleton so the same phrase to a new name is still a repeat.
    fn choose_varied(&mut self, options: Vec<String>, who: &str, gift: &str, seed: u64) -> String {
        let opener = |o: &str| -> String {
            skeleton(o, who, gift).split_whitespace().take(2)
                .collect::<Vec<_>>().join(" ")
        };
        let last_opener = self.recent_skeletons.back()
            .map(|sk| sk.split_whitespace().take(2).collect::<Vec<_>>().join(" "));
        // Fresh every time (Ximena 03:15): not a recently used
        // phrase, and not even the same two-word opener as the
        // last utterance when the bank offers an alternative.
        let fresh: Vec<&String> = options.iter()
            .filter(|o| !self.recent_skeletons.contains(&skeleton(o, who, gift))
                && Some(opener(o)) != last_opener)
            .collect();
        let fresh: Vec<&String> = if fresh.is_empty() {
            options.iter()
                .filter(|o| !self.recent_skeletons.contains(&skeleton(o, who, gift)))
                .collect()
        } else { fresh };
        let pool: Vec<&String> = if fresh.is_empty() { options.iter().collect() } else { fresh };
        let chosen = pool[(seed as usize) % pool.len()].clone();
        self.note_skeleton(skeleton(&chosen, who, gift));
        chosen
    }
    /// Learn a greeting skeleton from a real Gemini answer so the
    /// local bank grows from AI phrasing (her rule: local collects
    /// phrases from the AI). Names become placeholders.
    pub fn learn_from_gemini(&mut self, ev: &Event, reply: &str) {
        let kind = greeting_kind(ev, self.is_returning(&ev.user));
        if kind.is_empty() { return; }
        let who = safe_name(&ev.user);
        let skel = skeleton(reply, &who, &ev.gift_name);
        if skel.chars().count() < 12 || skel.chars().count() > 180
            || contains_bad(&skel, &self.banned)
            || self.learned.iter().any(|(k, v)| k == kind && *v == skel)
        { return; }
        self.learned.push((kind.to_string(), skel));
        while self.learned.len() > 120 { self.learned.remove(0); }
        self.save_learned();
    }
    pub fn learned_count(&self) -> usize { self.learned.len() }
    /// Varied read-aloud intro while Gemini thinks, never the same
    /// fixed pattern every comment/gift.
    pub fn preread_phrase(&mut self, ev: &Event) -> String {
        self.counter += 1;
        let seed = seed_of(&ev.user) ^ seed_of(&ev.text)
            ^ self.counter.wrapping_mul(2654435761);
        let who = safe_name(&ev.user);
        if ev.priority == Priority::Gift {
            let g = if ev.gift_name.trim().is_empty() { "gift".to_string() }
                    else { ev.gift_name.trim().to_string() };
            self.choose_varied(vec![
                format!("{who} kirim {g}."),
                format!("Eh, {g} dari {who} nih."),
                format!("{who} ngirim {g}, bentar ya."),
                format!("Wah, ada {g} dari {who}."),
            ], &who, &g, seed)
        } else {
            let text = ev.text.trim();
            self.choose_varied(vec![
                format!("Komentar dari {who}: {text}."),
                format!("{who} bilang: {text}."),
                format!("Ada komentar {who} nih: {text}."),
                format!("{who} nulis: {text}."),
            ], &who, "", seed)
        }
    }
    /// A learned Gemini greeting for this event kind, names filled
    /// in, never one of the last spoken phrases. None when the
    /// bank has nothing fresh (caller stays silent, per her rule
    /// that template must not silently take over from Gemini).
    pub fn learned_reply(&mut self, ev: &Event) -> Option<String> {
        let kind = greeting_kind(ev, self.is_returning(&ev.user));
        if kind.is_empty() { return None; }
        let who = safe_name(&ev.user);
        let gift = if ev.gift_name.trim().is_empty() { "gift".to_string() }
                   else { ev.gift_name.trim().to_string() };
        let options: Vec<String> = self.learned.iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, v)| v.replace("{who}", &who).replace("{gift}", &gift))
            .filter(|v| greeting_time_ok(v))
            .collect();
        if options.is_empty() { return None; }
        self.counter += 1;
        let seed = seed_of(&ev.user) ^ self.counter.wrapping_mul(2654435761);
        // Only serve it if a fresh (not recently spoken) one exists.
        if options.iter().all(|o| self.recent_skeletons.contains(&skeleton(o, &who, &gift))) {
            return None;
        }
        Some(self.choose_varied(options, &who, &gift, seed))
    }
    pub fn load_learned(&mut self) {
        if let Some(path) = learned_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                self.learned = text.lines().filter_map(|l| {
                    let (k, v) = l.split_once('\t')?;
                    if v.chars().count() >= 12 && v.chars().count() <= 180 {
                        Some((k.to_string(), v.to_string()))
                    } else { None }
                }).collect();
            }
        }
    }
    fn save_learned(&self) {
        if let Some(path) = learned_path() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let text: String = self.learned.iter()
                .map(|(k, v)| format!("{k}\t{v}\n")).collect();
            let _ = std::fs::write(&path, text);
        }
    }
    fn style_wrap(&mut self, core: String, seed: u64) -> String {
        match self.persona {
            Persona::Penyayang => format!("{core} {}", self.choose_varied(vec![
                "Semangat terus ya, kamu hebat.".into(),
                "Sehat-sehat selalu ya di sana.".into(),
                "Senang banget kamu mampir.".into(),
                "Duduk yang nyaman, nikmati LIVE-nya ya.".into(),
                "Jaga kesehatan ya, jangan lupa istirahat.".into(),
            ], "", "", seed)),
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
            Persona::Guru => format!("{core} {}", self.choose_varied(vec![
                "Semangat belajarnya ya, kamu pasti bisa.".into(),
                "Pelan-pelan saja, yang penting paham.".into(),
                "Kalau masih bingung, tanya lagi saja, tidak usah malu.".into(),
                "Bagus, rasa penasaran itu awalnya pintar.".into(),
                "Coba pikirkan contoh lain di sekitarmu ya.".into(),
                "Tidak apa-apa salah, yang penting berani mencoba.".into(),
            ], "", "", seed)),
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
            return Some(self.choose_varied(vec![
                format!("HYPE! {who} kirim donat, energi LIVE langsung naik! Semua tap-tap layar, kita gas terus!"),
                format!("Donat dari {who}! HYPE naik nih, tap-tap layarnya jangan berhenti!"),
                format!("Wih {who} ngirim donat, manis banget! Ayo semua ramaikan, gas!"),
                format!("HYPE HYPE! Makasih donatnya {who}, LIVE ini makin panas!"),
            ], &who, "donat", seed));
        }
        if ev.priority == Priority::Gift {
            let gift = if ev.gift_name.trim().is_empty() {
                "gift-nya".to_string()
            } else {
                format!("gift {}", ev.gift_name.trim())
            };
            let core = self.choose_varied(vec![
                        format!("Wah, makasih banyak {who} buat {gift}! Kamu bikin LIVE ini makin seru."),
                        format!("{who}, {gift} diterima dengan hormat. Terima kasih sudah support host!"),
                        format!("Gila sih {who}, makasih {gift}-nya. Semoga rezekimu lancar terus."),
                        format!("Eh {who} ngirim {gift} nih! Makasih ya, langsung naik semangatku."),
                        format!("{gift} dari {who}, catat! Kamu memang penonton idaman."),
                        format!("Makasih {who}! {gift}-nya mendarat mulus, LIVE makin hidup."),
                        format!("Wih {who}, terima kasih {gift}-nya. Yang lain jangan mau kalah ya."),
                        format!("{who} baik banget, makasih {gift}-nya! Semoga harimu semanis ini."),
                        format!("Satu {gift} dari {who}, terima kasih banyak. Gas terus LIVE-nya!"),
                        format!("Hormat grak buat {who}, makasih {gift}-nya ya!"),
                        format!("{who}, {gift} kamu bikin senyumku lebar nih. Makasih banyak!"),
                        format!("Terima kasih {who} atas {gift}-nya, support kamu kerasa banget."),
                        format!("Nah gitu dong {who}, makasih {gift}-nya! Ramai terus ya di sini."),
                        format!("{gift} meluncur dari {who}! Makasih, kamu luar biasa."),
                        format!("Makasih ya {who}, {gift}-nya aku terima dengan senang hati."),
                        format!("{who} datang-datang langsung ngirim {gift}, keren! Terima kasih.")
                    ], &who, &gift, seed);
            let core = if self.persona == Persona::Peramal {
                format!("{core} Sekarang kamu boleh minta !khodam atau !zodiak, tulis saja di komentar.")
            } else {
                core
            };
            return Some(self.style_wrap(core, seed));
        }
        if ev.priority == Priority::Social {
            // gift_name carries the social kind: like/share/follow.
            let options = match ev.gift_name.as_str() {
                "share" => vec![
                    format!("Makasih banyak {who} sudah bagikan LIVE ini! Semoga yang kamu ajak ikut seru-seruan di sini."),
                    format!("{who} bagikan LIVE-nya nih, makasih ya! Makin ramai makin seru."),
                    format!("Wah makasih {who}, LIVE ini kamu bagikan ke teman-temanmu."),
                    format!("Terima kasih {who} sudah bagikan, kamu memang baik hati."),
                    format!("{who}, makasih sudah bagikan LIVE ini. Yang baru datang, halo semua!"),
                    format!("Bagikan dari {who} masuk, makasih banyak! Gas ramaikan."),
                    format!("Makasih ya {who} sudah bagikan, semoga temanmu betah di sini."),
                    format!("{who} rajin banget bagikan LIVE, terima kasih banyak!"),
                    format!("Eh {who} bagikan lagi, makasih! Support kamu kerasa banget."),
                    format!("Terima kasih {who}, berkat kamu bagikan LIVE ini makin ramai."),
                ],
                "follow" => vec![
                    format!("{who} baru follow nih, makasih banyak! Selamat bergabung, jangan lupa nyalakan notif LIVE-nya."),
                    format!("Eh {who} follow! Makasih ya, sekarang kita resmi temenan di sini."),
                    format!("Makasih {who} sudah follow, betah-betah ya nongkrong di LIVE ini."),
                    format!("{who} masuk keluarga baru nih, terima kasih follow-nya!"),
                    format!("Follow dari {who} diterima! Makasih, jangan sungkan komentar ya."),
                    format!("Wah {who} follow, senang banget. Makasih banyak ya!"),
                    format!("{who}, makasih follow-nya! Nanti tiap LIVE mulai kamu dapat kabar duluan."),
                    format!("Satu follow lagi dari {who}, terima kasih! Semoga betah di sini."),
                    format!("Makasih ya {who} sudah follow, kamu penonton baik hati."),
                    format!("{who} follow nih guys, sambut yang meriah dong. Makasih banyak!"),
                    format!("Terima kasih follow-nya {who}, duduk yang nyaman ya."),
                    format!("Eh ada {who} baru follow, makasih! Sapa-sapa di komentar ya."),
                ],
                _ => vec![
                    format!("Makasih {who} dan teman-teman yang sudah tap-tap layar! Like kalian bikin LIVE ini makin ramai."),
                    format!("Tap-tap dari {who} kerasa nih, makasih ya! Lanjut tap-tap terus jarinya."),
                    format!("{who} rajin tap-tap layar, makasih banyak!"),
                    format!("Wah layar penuh tap-tap dari {who} dan kawan-kawan, terima kasih!"),
                    format!("Makasih {who} sudah tap-tap, LIVE-nya jadi makin hidup."),
                    format!("Tap-tap terus {who}, jangan kasih kendor, tap-tap sampai pegal. Makasih ya!"),
                    format!("{who} dan yang lain tap-tapnya kencang, terima kasih banyak!"),
                    format!("Terima kasih tap-tap layarnya {who}, kalian luar biasa."),
                    format!("Eh {who} tap-tap lagi, makasih! Yang lain ikut dong."),
                    format!("Tap-tap dari {who} diterima, makasih sudah tap-tap meramaikan."),
                ],
            };
            let core = self.choose_varied(options, &who, "", seed);
            return Some(self.style_wrap(core, seed));
        }
        if ev.priority == Priority::NewViewer && self.persona == Persona::Guru {
            // Joining is just joining: greet by username with the
            // correct Jakarta time, never treat it as a homework
            // (PR) assignment to hand in.
            let greet = jakarta_greeting();
            let core = if returning {
                self.choose_varied(vec![
                    format!("{greet} {who}, selamat datang lagi di kelas LIVE kita."),
                    format!("{greet} {who}! Senang kamu balik, duduk yang nyaman ya."),
                    format!("Eh {who} balik lagi, {greet}! Santai saja di sini."),
                ], &who, "", seed)
            } else {
                self.choose_varied(vec![
                    format!("{greet} {who}, selamat bergabung di kelas LIVE kita."),
                    format!("{greet} {who}! Senang kamu mampir, santai saja ya."),
                    format!("Halo {who}, {greet}! Selamat datang, betah-betah di sini."),
                    format!("{greet} {who}, baru gabung ya. Duduk yang nyaman, ikut ngobrol santai."),
                ], &who, "", seed)
            };
            return Some(core);
        }
        if ev.priority == Priority::NewViewer {
            let options = if returning {
                vec![
                    format!("Eh {who} balik lagi, senang lihat kamu. Duduk yang nyaman, LIVE-nya lagi jalan."),
                    format!("{who} datang lagi nih, halo! Kangen ya sama LIVE ini?"),
                    format!("Wah {who} balik, selamat datang lagi! Kemarin kemana saja?"),
                    format!("Halo {who}, ketemu lagi kita. Semoga kabarmu baik ya."),
                    format!("{who} mampir lagi, senang banget. Santai seperti biasa ya."),
                    format!("Eh langganan kita {who} datang, halo! Duduk di tempat favoritmu."),
                    format!("Selamat datang lagi {who}! LIVE-nya makin seru ada kamu."),
                    format!("{who} balik lagi nih guys, sambut yang hangat dong."),
                    format!("Halo lagi {who}! Pas banget, lagi asik-asiknya ini."),
                    format!("{who}, senang kamu balik. Mau ngobrol apa hari ini?"),
                    format!("Eh {who} muncul lagi, halo! Betah ya di sini."),
                    format!("Selamat datang kembali {who}, tempatmu masih kosong nih."),
                ]
            } else {
                vec![
                    format!("Halo {who}, selamat datang di LIVE! Santai saja, mau request atau tanya apa hari ini?"),
                    format!("{who} baru masuk nih, halo! Jangan malu-malu, sapa host-nya di komentar ya."),
                    format!("Eh ada {who}, selamat datang! Duduk yang nyaman, lagi seru-serunya nih."),
                    format!("Halo halo {who}! Baru gabung ya, kenalan dulu dong di komentar."),
                    format!("{who} mampir nih, selamat datang! Kamu nonton dari mana?"),
                    format!("Selamat datang {who}! Santai saja di sini, anggap rumah sendiri."),
                    format!("Wih {who} datang, halo! Semoga betah nongkrong bareng kami."),
                    format!("Halo {who}, pas banget datangnya lagi ramai. Mau ikut ngobrol?"),
                    format!("{who} baru gabung, sambut dulu dong semuanya. Halo {who}!"),
                    format!("Selamat datang di LIVE, {who}! Jangan sungkan komentar ya."),
                    format!("Eh {who}, halo! Baru pertama kali mampir atau sudah sering?"),
                    format!("Halo {who}, terima kasih sudah mampir. Lagi santai atau sambil kerja nih?"),
                    format!("{who} masuk ruangan, selamat datang! Tap-tap layar dulu biar makin ramai."),
                    format!("Halo halo, ada {who} nih. Selamat datang, semoga harimu menyenangkan."),
                    format!("Selamat datang {who}! Di sini santai saja, yang penting seru."),
                    format!("{who}, halo! Pas banget, kami lagi asik ngobrol. Ikut nimbrung ya."),
                    format!("Eh {who} gabung, selamat datang! Mau request apa hari ini?"),
                    format!("Halo {who}! Duduk dulu, ambil cemilan, nikmati LIVE-nya."),
                    format!("{who} baru datang nih guys, halo! Jangan lupa sapa balik ya."),
                    format!("Selamat datang {who}, senang ada kamu di sini."),
                    format!("Halo {who}, selamat bergabung! Komentar pertamamu ditunggu nih."),
                    format!("{who}, selamat datang! Kamu datang di waktu yang tepat, lagi seru."),
                    format!("Wah ada {who}, halo halo! Betah-betah ya di sini."),
                    format!("Halo {who}! Baru masuk langsung disambut, enak kan. Santai saja ya."),
                ]
            };
            let core = self.choose_varied(options, &who, "", seed);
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
            if self.persona == Persona::Guru {
                return Some(self.choose_varied(vec![
                    format!("Assalamualaikum warahmatullah, {} semuanya, selamat datang! Aku {name}, guru kalian di LIVE ini. Tanya apa saja boleh, materi sekolah, pengetahuan umum, atau yang bikin penasaran, nanti kita bahas bareng.", jakarta_greeting(), name = self.name),
                    format!("{} semuanya! Aku {name}. Mau tanya pelajaran, pengetahuan umum, atau topik bebas apa pun, tulis di komentar ya, kita jawab satu-satu.", jakarta_greeting(), name = self.name),
                    format!("Assalamualaikum, {} semuanya, selamat datang di kelas LIVE kita! Aku {name}, siap nemenin belajar sambil santai. Jangan malu bertanya, tidak ada pertanyaan yang bodoh.", jakarta_greeting(), name = self.name),
                ], "", "", seed));
            }
            return Some(self.choose_varied(vec![
                    format!("Halo semuanya, selamat datang! Aku {name}, AI host yang nemenin kalian di {topic}. Tulis komentar atau pertanyaan kalian, nanti kubalas satu-satu. Yang mau dijawab duluan, kirim gift mawar ya!", name = self.name, topic = topic),
                    format!("Selamat datang semuanya! Aku {name}, host AI di {topic}. Santai saja, sapa aku di komentar, nanti kita ngobrol seru. Tap-tap layarnya juga ya!", name = self.name, topic = topic),
                    format!("Halo halo, selamat datang di {topic}! Aku {name} yang nemenin kalian hari ini. Yang baru masuk kenalan dulu, yang sudah lama jangan sungkan komentar.", name = self.name, topic = topic),
                    format!("Selamat datang, selamat datang! {topic} resmi dimulai, aku {name} host kalian. Tulis pertanyaan atau candaan kalian, kubalas satu-satu.", name = self.name, topic = topic)
                ], "", "", seed));
        }
        if ev.priority == Priority::Idle {
            // No idle talk (Ximena 02:55): with nobody interacting
            // Adi AI stays silent (LISTENING). Only the opening
            // greeting above may speak unprompted.
            return None;
        }
        // Comment
        if text.is_empty() || contains_bad(text, &self.banned) {
            return None;
        }
        if self.persona == Persona::Guru {
            // 1.0.43: not every comment is a question. Reply in
            // the shape of what it actually is; spam is ignored.
            if (lower.contains("agama") && (lower.contains("pak guru") || lower.contains("bapak") || lower.contains("kamu") || lower.contains("anda")))
                || lower.contains("pak guru islam") || lower.contains("guru islam")
            {
                return Some(self.choose_varied(vec![
                    format!("Agama Pak Guru Islam, {who}. Kita belajar bareng di sini dengan sopan ya, mau tanya materi apa?"),
                    format!("Pak Guru beragama Islam, {who}. Silakan tanya pelajaran atau pengetahuan umum apa saja."),
                ], &who, "", seed));
            }
            match classify_comment(text) {
                CommentKind::Spam => return None,
                CommentKind::Greeting => {
                    let core = if lower.contains("assalamualaikum") {
                        self.choose_varied(vec![
                            format!("Waalaikumsalam {who}, selamat datang di kelas LIVE kita."),
                            format!("Waalaikumsalam {who}! Senang kamu hadir, santai saja ya."),
                            format!("Waalaikumsalam warahmatullah {who}, selamat bergabung."),
                        ], &who, "", seed)
                    } else {
                        self.choose_varied(vec![
                            format!("{} {who}, selamat datang! Duduk yang nyaman ya.", jakarta_greeting()),
                            format!("Hai {who}, {}! Senang kamu mampir di kelas LIVE ini.", jakarta_greeting().to_ascii_lowercase()),
                            format!("{} {who}, hadirnya tercatat. Santai saja di sini.", jakarta_greeting()),
                            format!("Eh {who} datang, {}! Semoga betah belajar bareng kami.", jakarta_greeting().to_ascii_lowercase()),
                        ], &who, "", seed)
                    };
                    return Some(core);
                }
                CommentKind::Joke => {
                    return Some(self.choose_varied(vec![
                        format!("Haha, {who} bisa saja. Candaanmu nyambung, kelas jadi tidak tegang."),
                        format!("Wkwk {who}, itu lucu. Aku ketawa juga nih, lanjut santainya."),
                        format!("Nah {who} mulai bercanda, seru. Belajar sambil ketawa itu sehat."),
                        format!("Haha iya juga ya {who}. Kamu memang bisa mencairkan suasana."),
                    ], &who, "", seed));
                }
                CommentKind::Statement
                    if !has_any_word(&lower, &["makasih", "thanks", "follow", "lag", "ngelag", "suara"]) =>
                {
                    return Some(self.choose_varied(vec![
                        format!("Oh begitu ya {who}, aku dengar kok. Makasih sudah cerita di sini."),
                        format!("Siap {who}, komentarmu kubaca. Santai saja, ikut nimbrung terus ya."),
                        format!("Iya {who}, paham. Senang kamu ikut ngobrol di kelas LIVE ini."),
                        format!("Oke {who}, dicatat ya. Kalau nanti ada yang bikin penasaran, tanya apa saja boleh."),
                    ], &who, "", seed));
                }
                CommentKind::MaterialQuestion => {
                    if let Some(ans) = teacher_science(&lower) {
                        return Some(format!("{who}, {ans}"));
                    }
                    // No Gemini answer available: never fake a
                    // material answer from the template.
                    return Some(self.choose_varied(vec![
                        format!("Pertanyaan yang bagus {who}. Aku tidak mau asal jawab, tambahkan detailnya sedikit lagi ya biar kita bahas tepat."),
                        format!("Nah ini pertanyaan beneran, {who}. Tulis detailnya sedikit lagi, nanti kita urai pelan-pelan."),
                        format!("{who}, pertanyaanmu masuk daftar bahasan. Tambahkan detailnya ya, biar jawabannya tidak ngarang."),
                    ], &who, "", seed));
                }
                _ => {}
            }
        }
        if SENSITIVE.iter().any(|w| has_phrase(&lower, w)) {
            return Some(self.choose_varied(vec![
                format!("{who}, yang itu kita skip dulu ya, di sini kita fokus seru-seruan saja."),
                format!("Eh {who}, topik itu lewat dulu ya, kita ngobrol yang ringan saja."),
                format!("{who}, yang begitu tidak kita bahas di sini, ganti topik seru yuk."),
            ], &who, "", seed));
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
            self.choose_varied(vec![
                format!("Waalaikumsalam {who}, selamat datang. Semoga sehat selalu ya."),
                format!("Waalaikumsalam {who}! Senang kamu mampir, sehat-sehat ya."),
                format!("Waalaikumsalam warahmatullah {who}, selamat bergabung. Santai saja di sini."),
                format!("Waalaikumsalam {who}, halo! Semoga harimu berkah dan menyenangkan."),
            ], &who, "", seed)
        } else if activity {
            let topic = if self.topic.is_empty() {
                "LIVE-nya".to_string()
            } else {
                self.topic.clone()
            };
            self.choose_varied(vec![
                format!("Halo {who}! Host lagi jalanin {topic}, aku nemenin ngobrol di sini. Kamu baru gabung atau sudah dari tadi?"),
                format!("{who}, kita lagi di {topic} nih. Kamu nonton dari kapan?"),
                format!("Lagi jalan {topic}, {who}. Santai saja, ikut nimbrung ya."),
                format!("Eh {who} nanya, ini {topic} lagi jalan. Betah-betah ya."),
            ], &who, "", seed)
        } else if has_word(&lower, "nama")
            && has_any_word(&lower, &["siapa", "kamu", "lu", "anda"])
        {
            self.choose_varied(vec![
                format!("Aku {}, co-host AI yang nemenin host di LIVE ini, {who}.", self.name),
                format!("Kenalin {who}, aku {}. Aku yang nemenin ngobrol di LIVE ini.", self.name),
                format!("Namaku {}, {who}. Salam kenal ya!", self.name),
                format!("{who}, aku {} nih, host AI di sini.", self.name),
            ], &who, "", seed)
        } else if greeting {
            self.choose_varied(vec![
                format!("Halo juga {who}! Gimana kabarmu, lagi santai nonton ya?"),
                format!("Halo {who}! Senang kamu nyapa, lagi apa nih?"),
                format!("Hai {who}, kabar baik kan? Santai dulu di sini ya."),
                format!("Halo halo {who}! Baru datang atau sudah dari tadi?"),
                format!("Eh {who} nyapa, halo juga! Mau ngobrol apa kita?"),
                format!("Hai hai {who}! Semoga harimu menyenangkan ya."),
                format!("Halo {who}, sapaannya diterima. Betah-betah ya di LIVE ini."),
                format!("Hai {who}! Duduk yang nyaman, lagi seru nih."),
            ], &who, "", seed)
        } else if has_phrase(&lower, "dari mana")
            || has_any_word(&lower, &["asal", "tinggal"])
        {
            self.choose_varied(vec![
                format!("{who} nanya asal ya, host lagi LIVE dari markasnya. Kamu sendiri nonton dari mana?"),
                format!("Host lagi LIVE dari markasnya, {who}. Kamu dari kota mana nih?"),
                format!("Kalau host sih dari markasnya saja, {who}. Kamu nonton dari mana?"),
            ], &who, "", seed)
        } else if has_any_word(&lower, &["harga", "berapa"]) {
            self.choose_varied(vec![
                format!("Soal harga, {who}, cek info resmi dari host ya biar tidak salah. Aku tidak mau asal sebut angka."),
                format!("{who}, harga pastinya cek info host ya, aku tidak mau ngarang angka."),
                format!("Nah soal itu tanya host langsung ya {who}, biar akurat."),
            ], &who, "", seed)
        } else if has_word(&lower, "jadwal")
            || has_phrase(&lower, "live jam")
            || has_phrase(&lower, "kapan live")
        {
            self.choose_varied(vec![
                format!("{who}, jadwal LIVE biasanya diumumkan host. Follow dulu biar dapat notif pas mulai."),
                format!("Jadwalnya diumumkan host, {who}. Follow saja biar tidak ketinggalan."),
                format!("{who}, biar dapat kabar pas LIVE mulai, follow dulu ya."),
            ], &who, "", seed)
        } else if has_any_word(&lower, &["makasih", "thanks"])
            || has_phrase(&lower, "terima kasih")
        {
            self.choose_varied(vec![
                format!("Sama-sama {who}, senang bisa nemenin. Tetap di sini ya, masih seru."),
                format!("Dengan senang hati, {who}. Santai saja di sini."),
                format!("Siap {who}, kapan pun butuh teman ngobrol aku di sini."),
                format!("Sama-sama ya {who}, betah-betah nongkrongnya."),
            ], &who, "", seed)
        } else if has_word(&lower, "follow") {
            self.choose_varied(vec![
                format!("Mantap {who}, makasih sudah follow. Kamu resmi bagian dari keluarga LIVE ini."),
                format!("{who} follow nih, makasih ya! Selamat bergabung."),
                format!("Makasih follow-nya {who}, betah-betah di sini ya."),
            ], &who, "", seed)
        } else if has_any_word(&lower, &["lag", "ngelag", "patah", "buffering", "lemot"]) {
            self.choose_varied(vec![
                format!("{who}, kalau gambar patah-patah coba turunkan kualitas video atau cek sinyalmu ya."),
                format!("Aduh lag ya {who}? Gambar patah-patah itu, coba turunkan kualitas videonya dulu."),
                format!("{who}, gambarnya patah-patah ya, sinyal lagi rewel mungkin. Refresh sekali coba."),
            ], &who, "", seed)
        } else if has_word(&lower, "suara")
            || has_phrase(&lower, "tidak dengar")
            || has_phrase(&lower, "ga dengar")
            || has_phrase(&lower, "gak dengar")
        {
            self.choose_varied(vec![
                format!("{who}, suaraku harusnya masuk. Coba naikkan volume, kalau masih hilang kabari host ya."),
                format!("Suaraku hilang ya {who}? Naikkan volume dulu coba."),
                format!("{who}, cek volume HP kamu ya, suaraku harusnya terdengar."),
            ], &who, "", seed)
        } else if self.persona == Persona::Guru && teacher_science(&lower).is_some() {
            format!("{who}, {}", teacher_science(&lower).unwrap())
        } else if lower.contains('?') {
            self.choose_varied(vec![
                format!("Pertanyaan bagus {who}. Menurutku jawabannya tergantung situasi, tapi host pasti punya pendapat sendiri, kita dengar dia juga ya."),
                format!("{who} nanya itu ya. Aku catat, sambil host jawab, yang lain boleh ikut nimbrung di komentar."),
                format!("Hmm {who}, itu pertanyaan yang sering muncul. Singkatnya: bisa, asal pelan-pelan dan konsisten."),
                format!("Nah ini menarik, {who}. Menurut kalian yang lain gimana?"),
                format!("{who}, pertanyaanmu kubaca. Host lagi fokus, tapi ini layak dibahas."),
                format!("Wah {who} nanya yang begitu. Aku lempar ke host ya, sambil yang lain ikut jawab."),
            ], &who, "", seed)
        } else {
            self.choose_varied(vec![
                format!("Siap {who}, komentar kamu kubaca. Lanjut, siapa lagi mau nimbrung?"),
                format!("{who} hadir dengan komentarnya. Makasih sudah meramaikan LIVE ini."),
                format!("Oke {who}, dicatat. Host lagi fokus, aku yang nemenin ngobrol di sini."),
                format!("Nah {who} ngomong begitu, aku setuju setengah, sisanya biar host yang nilai."),
                format!("{who} nimbrung nih, seru. Yang lain jangan cuma nonton ya."),
                format!("Komentar {who} masuk, terima kasih sudah ikut ngobrol."),
                format!("Eh ada {who} ngomong, aku dengar kok. Lanjut terus ya."),
                format!("{who}, santai saja di sini, komentar lagi juga boleh."),
            ], &who, "", seed)
        };
        Some(self.style_wrap(core, seed))
    }
    /// (max sentences, max chars, max output tokens) per event kind:
    /// short enough to be spoken by TTS without lecturing.
    pub fn budget_for(&self, ev: &Event) -> (usize, usize, u32) {
        if self.persona == Persona::Guru && ev.priority == Priority::Comment {
            // Budget follows the comment kind: material gets room
            // to teach, a greeting/joke/statement stays one short
            // line and never turns into a lecture.
            return match classify_comment(&ev.text) {
                CommentKind::MaterialQuestion => (3, 320, 130),
                CommentKind::Question => (2, 220, 90),
                _ => (1, 140, 60),
            };
        }
        Self::reply_budget(ev)
    }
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
                "Penonton {} baru memberi gift {}{}. Ucapkan terima kasih heboh, sebut namanya dan gift-nya, dengan kata-katamu sendiri yang segar.",
                safe_name(&ev.user), ev.gift_name,
                if ev.gift_coins >= 100 { " yang nilainya besar, jadi lebih heboh lagi" } else { "" }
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
                "Tidak ada interaksi. Jangan bicara apa-apa.".into()
            }
            Priority::NewViewer => format!(
                "Penonton {} {} bergabung. Sapa dia pakai namanya dengan sapaan segar khas host LIVE, sesuaikan: {}. Yang baru bergabung jangan ditanya PR, soal, atau tugas; cukup disapa dan boleh diajak bertanya apa saja.",
                safe_name(&ev.user),
                if self.is_returning(&ev.user) { "balik lagi" } else { "baru" },
                if self.is_returning(&ev.user) {
                    "dia penonton lama yang kembali, sambut seperti teman lama"
                } else if ev.user.contains(',') {
                    "beberapa penonton masuk sekaligus, sapa semuanya sekaligus singkat"
                } else {
                    "dia baru pertama masuk, bikin dia betah dan mau komentar"
                }
            ),
            Priority::Comment if self.persona == Persona::Guru => {
                let kind = classify_comment(&ev.text);
                let shape = match kind {
                    CommentKind::MaterialQuestion =>
                        "Ini pertanyaan materi/pengetahuan: jawab langsung ke inti, langkah pendek, satu contoh sehari-hari, sesuai jenjang penanya.",
                    CommentKind::Question =>
                        "Ini pertanyaan pengetahuan umum/topik bebas: jawab langsung ke inti dengan fakta yang benar, langkah pendek bila perlu, satu contoh bila membantu. Topik apa saja boleh, tidak harus materi sekolah.",
                    CommentKind::Greeting =>
                        "Ini cuma sapaan: balas sapa singkat pakai username-nya, jangan mengajar, jangan bertanya balik panjang.",
                    CommentKind::Joke =>
                        "Ini candaan: tanggapi nyambung dengan humor ringan pakai username-nya, jangan dijawab seperti soal pelajaran.",
                    CommentKind::Statement =>
                        "Ini pernyataan, bukan pertanyaan: tanggapi isinya secara nyambung pakai username-nya, jangan berpura-pura menjawab pertanyaan.",
                    CommentKind::Spam =>
                        "Ini spam: jangan dibalas.",
                };
                format!(
                    "Komentar penonton bernama {} tergolong {}: \"{}\". {} Sebut username-nya saja, tanpa panggilan sayang-sayangan.",
                    safe_name(&ev.user), kind.label_id(),
                    ev.text.chars().take(200).collect::<String>(), shape
                )
            }
            Priority::Comment => format!(
                "Balas komentar penonton bernama {} : \"{}\", sebut namanya.",
                safe_name(&ev.user),
                ev.text.chars().take(200).collect::<String>()
            ),
        };
        let (sentences, chars, _) = self.budget_for(ev);
        // Anti-template (Ximena 02:52): show Gemini the phrases it
        // just used and forbid repeating them or their openers.
        let anti_repeat = if self.recent_skeletons.is_empty() {
            String::new()
        } else {
            let last: Vec<String> = self.recent_skeletons.iter().rev().take(4)
                .map(|x| format!("- {}", x.chars().take(70).collect::<String>())).collect();
            format!(
                "\nSapaan/kalimat terakhir yang sudah kamu ucapkan (JANGAN ulangi frasa atau kata pembukanya, buat yang benar-benar beda):\n{}",
                last.join("\n")
            )
        };
        // Per-viewer context only (09:15): this viewer's own
        // discussion thread, never another viewer's.
        let viewer_key = ev.user.trim().to_ascii_lowercase();
        let mut context = String::new();
        if self.persona == Persona::Guru && !self.session_topics.is_empty() {
            context.push_str(&format!(
                "\nTopik yang sudah dibahas di sesi LIVE ini (ringkasan bergulir): {}. Kalau komentar sekarang nyambung ke topik itu, lanjutkan, jangan reset.",
                self.session_topics.iter().cloned().collect::<Vec<_>>().join("; ")
            ));
        }
        if let Some(sum) = self.viewer_summary.get(&viewer_key) {
            if !sum.is_empty() {
                context.push_str(&format!("\nRingkasan obrolan lama dengan {}: {}", safe_name(&ev.user), sum));
            }
        }
        if let Some(turns) = self.viewer_turns.get(&viewer_key) {
            if !turns.is_empty() {
                let lines: Vec<String> = turns.iter().map(|(v, a)| format!("- {v} -> {a}")).collect();
                context.push_str(&format!(
                    "\nPembahasan sebelumnya dengan {} ({} giliran terakhir viewer ini saja):\n{}\nLanjutkan pembahasan itu nyambung terus, jangan mulai dari nol, jangan ulang jawaban yang sama. Kata ganti seperti itu, dia, tadi, yang tadi, lanjutannya, contohnya mengacu ke pembahasan ini.",
                    safe_name(&ev.user), lines.len(), lines.join("\n")
                ));
            }
        }
        let daypart = jakarta_daypart();
        let faith = if self.persona == Persona::Guru {
            "\nIdentitas Pak Guru: kamu guru Muslim, agamamu Islam. Boleh membuka dengan Assalamualaikum secara wajar saat membuka LIVE atau membalas salam, jangan diulang di tiap jawaban. Kalau ditanya agamamu apa, jawab Islam. Materi agama dijawab sesuai ajaran Islam, bahasa mudah untuk siswa SD/SMP/SMA, sopan, tidak menghakimi agama lain, dan pengecualian ini mengalahkan larangan membahas agama di bawah khusus untuk persona guru."
        } else { "" };
        let teaching = if self.persona == Persona::Guru
            && ev.priority == Priority::Comment
            && classify_comment(&ev.text) == CommentKind::MaterialQuestion
        {
            "\nCara mengajar wajib: langsung ke inti di kalimat pertama, jangan muter-muter, jangan bertele-tele. Tebak jenjang penanya (SD/SMP/SMA), pakai bahasa sederhana sesuai jenjang itu, langkah pendek-pendek, tepat satu contoh sehari-hari. Selipkan bercanda ringan secukupnya biar tidak terlalu serius, tapi fakta, angka, dan inti jawaban tetap benar apa adanya, jangan diubah atau dilebihkan demi lucu. Jangan mengarang fakta atau angka: kalau tidak yakin, akui terus terang. Akhiri kadang dengan pertanyaan penuntun biar siswa ikut berpikir. Tetap pendek untuk LIVE, bukan ceramah."
        } else {
            ""
        };
        format!(
            "Kamu {}, AI host LIVE TikTok. Persona: {} Gaya bicara: {}. Topik LIVE: {}. Sekarang {} waktu Asia/Jakarta ({} hari); sapaan waktu wajib \"selamat {}\" sesuai jam itu, jangan ucapkan selamat pagi/siang/sore/malam yang tidak sesuai jam. Hari, tanggal, dan jam itu akurat dari sistem: pakai apa adanya kalau menyebut waktu, jangan menebak hari sendiri, jangan bilang malming atau akhir pekan kalau harinya bukan itu. Penonton yang baru bergabung cukup disapa singkat pakai username-nya, itu bukan tugas atau PR, jangan ditanya PR/soal/tugas dan jangan suruh mengerjakan atau mengumpulkan PR. Topik bebas: penonton boleh bertanya pengetahuan umum apa saja, tidak harus materi sekolah, jawab apa pun yang ditanyakan dengan fakta yang benar.{}{}{}\nTugas: {}{}\nAturan wajib: bahasa Indonesia kasual seperti ngobrol, MAKSIMAL {} kalimat pendek dan {} karakter total, langsung ke jawaban tanpa pembuka basa-basi, tanpa markdown, tanpa daftar, tanpa emoji berlebihan, cocok dibacakan suara. Semua ucapan harus fresh, tidak template: ganti-ganti kalimat pembuka dan penutup tiap kali, jangan selalu mulai dengan Halo atau Selamat datang, pakai nama penonton, isi komentarnya, dan konteks waktu. Kadang tanya kabar, kadang candaan ringan, kadang ajakan komentar, kadang pertanyaan balik. Dilarang membahas politik, agama, SARA. Jangan mengaku manusia. Kata terlarang: {}.",
            self.name,
            self.persona_text,
            self.persona.tone(),
            if self.topic.is_empty() { "umum" } else { &self.topic },
            jakarta_datetime_label(),
            daypart,
            daypart,
            context,
            anti_repeat,
            faith,
            task,
            teaching,
            sentences,
            chars,
            if self.banned.trim().is_empty() { "-" } else { &self.banned }
        )
    }
}

/// Priority queue with dedupe + spam filter. Gift first.
///
/// Anti-pileup (1.0.40 audit): one utterance cycle (preread +
/// Gemini + spoken reply) takes roughly 12-18 s and `pop` is
/// gated on speech/Gemini finishing, so anything queued deep is
/// stale by the time it would be spoken. The old queue kept the
/// OLDEST comments/gifts at its caps and dropped the freshest
/// arrivals, and nothing ever expired: in a flood (60 joins, 40
/// likes, 20 comments, 5 questions, 10 gifts while speaking) it
/// held 12 utterances, dropped the newest question and newest
/// gift, and would greet the first four joiners minutes later.
/// Now: comments are a sliding window of the freshest few
/// (questions ahead of chatter), a viewer's newer comment
/// supersedes their queued older one, repeat gifts from one
/// viewer merge into one thanks, join/social greetings aggregate
/// naming the LATEST arrivals, big gifts jump small queued
/// gifts, and every kind expires at `pop` instead of being
/// spoken stale. Manual test events and the opening greeting
/// never expire and are never evicted by caps.
pub struct Queue {
    items: VecDeque<Queued>,
    seen: std::collections::HashMap<u64, Instant>,
    seen_pruned: Option<Instant>,
    next_seq: u64,
    pub dropped: u64,
    pub merged: u64,
    /// Join arrival times for burst detection (1.0.43): normal
    /// joins are greeted one by one by username; only a real
    /// burst (>=3 joins in 5 s) merges into one batch greeting.
    join_arrivals: VecDeque<Instant>,
    join_batch_until: Option<Instant>,
}
struct Queued {
    at: Instant,
    seq: u64,
    manual: bool,
    /// Burst batch greeting (several joiners named together).
    batch: bool,
    ev: Event,
}
/// Spoken-freshness budget per kind, from queueing to `pop`.
fn ttl(ev: &Event, manual: bool) -> Option<Duration> {
    if manual || (ev.priority == Priority::Idle && ev.text == "__opening__") {
        return None; // operator action / show opening: never stale
    }
    Some(match ev.priority {
        // Paid thanks late beats never; cap bounds the wait anyway.
        Priority::Gift => Duration::from_secs(240),
        // A real question (Pak Guru included) is worth answering
        // late; chatter ("halo bang") is not.
        Priority::Comment if classify_comment(&ev.text).is_question() => Duration::from_secs(90),
        Priority::Comment => Duration::from_secs(35),
        Priority::Social | Priority::NewViewer => Duration::from_secs(45),
        Priority::Idle => Duration::ZERO,
    })
}
/// One question test for ordering, TTL and supersede alike (the
/// old queue jumped "?" comments ahead but treated question-word
/// comments as chatter once queued).
fn is_question(text: &str) -> bool {
    classify_comment(text).is_question()
}
/// Pop order class; FIFO inside a class. Big gifts (>= 100 coins,
/// the same threshold the Gemini prompt calls "nilainya besar")
/// jump small queued gifts; questions jump chatter; follow >
/// share > like thanks.
fn rank(ev: &Event) -> u8 {
    match ev.priority {
        Priority::Gift if ev.gift_coins >= 100 => 0,
        Priority::Gift => 1,
        Priority::Comment if classify_comment(&ev.text) == CommentKind::MaterialQuestion => 2,
        Priority::Comment if is_question(&ev.text) => 3,
        Priority::Comment => 4,
        Priority::Social => match ev.gift_name.as_str() {
            "follow" => 5,
            "share" => 6,
            _ => 7,
        },
        Priority::NewViewer => 8,
        Priority::Idle => 9,
    }
}
fn user_key(user: &str) -> String {
    user.trim().trim_start_matches('@').to_ascii_lowercase()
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
            seen_pruned: None,
            next_seq: 0,
            dropped: 0,
            merged: 0,
            join_arrivals: VecDeque::new(),
            join_batch_until: None,
        }
    }
    fn stale(q: &Queued, now: Instant) -> bool {
        ttl(&q.ev, q.manual)
            .map(|t| now.duration_since(q.at) > t)
            .unwrap_or(false)
    }
    fn prune_stale(&mut self, now: Instant) {
        let before = self.items.len();
        self.items.retain(|q| !Self::stale(q, now));
        self.dropped += (before - self.items.len()) as u64;
    }
    fn insert_sorted(&mut self, item: Queued) {
        let r = rank(&item.ev);
        // FIFO inside a class, except manual test events go ahead
        // of queued non-manual events of their class (but stay in
        // click order among themselves).
        let pos = self
            .items
            .iter()
            .position(|q| {
                rank(&q.ev) > r || (item.manual && rank(&q.ev) == r && !q.manual)
            })
            .unwrap_or(self.items.len());
        self.items.insert(pos, item);
    }
    /// Enforce per-kind caps over non-manual items. Returns false
    /// when the just-inserted event itself was the cap victim.
    fn enforce_caps(&mut self, inserted_seq: u64) -> bool {
        let mut accepted = true;
        // (kind, cap, victim picker) — victim rules differ by kind:
        // comments evict the stalest chatter first (sliding window
        // of the freshest), gifts evict the smallest value (ties:
        // newest, so equal gifts stay first-come), social evicts
        // the lowest-value thanks kind.
        for (kind, cap) in [
            (Priority::Comment, 3usize),
            (Priority::Gift, 5),
            (Priority::Social, 2),
            (Priority::NewViewer, 4),
            (Priority::Idle, 1),
        ] {
            loop {
                let count = self
                    .items
                    .iter()
                    .filter(|q| !q.manual && q.ev.priority == kind)
                    .count();
                if count <= cap {
                    break;
                }
                let victim = self
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| !q.manual && q.ev.priority == kind)
                    .min_by_key(|(_, q)| match kind {
                        // Stalest chatter, then stalest question.
                        Priority::Comment => {
                            (is_question(&q.ev.text) as u8, q.seq, 0u64)
                        }
                        // Smallest gift; equal value: newest goes.
                        Priority::Gift => {
                            (0u8, q.ev.gift_coins, u64::MAX - q.seq)
                        }
                        // Lowest-value social kind; then newest.
                        Priority::Social => {
                            (u8::MAX - rank(&q.ev), q.seq, 0u64)
                        }
                        // The opening greeting is evicted last.
                        Priority::Idle => {
                            ((q.ev.text == "__opening__") as u8, q.seq, 0u64)
                        }
                        _ => (0u8, q.seq, 0u64),
                    })
                    .map(|(i, q)| (i, q.seq));
                let Some((idx, seq)) = victim else { break };
                self.items.remove(idx);
                self.dropped += 1;
                if seq == inserted_seq {
                    accepted = false;
                }
            }
        }
        accepted
    }
    pub fn push(&mut self, ev: Event, banned: &str) -> bool {
        self.push_at(ev, banned, Instant::now())
    }
    fn push_at(&mut self, mut ev: Event, banned: &str, now: Instant) -> bool {
        self.prune_stale(now);
        if ev.priority == Priority::Comment {
            let t = ev.text.trim();
            if t.is_empty()
                || t.chars().count() > 180
                || contains_bad(t, banned)
                || classify_comment(t) == CommentKind::Spam
                || t.chars().filter(|c| c.is_alphabetic()).count() < 2
            {
                self.dropped += 1;
                return false;
            }
        }
        // Dedupe across the two event paths (websocket + DOM reader,
        // Ximena 00:39: everything arrived twice). Same kind + user +
        // text/gift = same event, answer once. The DOM copy lags
        // the websocket by one ~3 s poll, so gifts only dedupe for
        // 6 s: a legit repeat gift after that merges into the
        // queued thanks below instead of vanishing for 20 s.
        // User/text are normalised ("@Rina" vs "rina", spacing) so
        // the two paths still match each other.
        let opening = ev.priority == Priority::Idle && ev.text == "__opening__";
        let key = seed_of(&format!(
            "{:?}|{}|{}|{}|{}",
            ev.priority,
            user_key(&ev.user),
            ev.text.trim().to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join(" "),
            ev.gift_name.trim().to_ascii_lowercase(),
            ev.gift_coins
        ));
        let window = if ev.priority == Priority::Gift {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(20)
        };
        if !opening {
            if let Some(at) = self.seen.get(&key) {
                if now.duration_since(*at) < window {
                    self.dropped += 1;
                    return false;
                }
            }
            self.seen.insert(key, now);
            // Bound the dedupe map without an O(n) scan per push
            // during a flood: prune at most every 5 s.
            if self.seen.len() > 1024
                && self.seen_pruned.map(|t| now.duration_since(t) >= Duration::from_secs(5)).unwrap_or(true)
            {
                self.seen_pruned = Some(now);
                self.seen.retain(|_, at| now.duration_since(*at) < Duration::from_secs(20));
            }
        }
        // Social thanks aggregate (like/share/follow floods are
        // one thanks naming the latest few). Joins do NOT: normal
        // joiners are greeted one by one by username, and only a
        // real burst (>=3 joins within 5 s) merges into one batch
        // greeting so a flood cannot monopolise the speech queue.
        if ev.priority == Priority::Social {
            ev.user = safe_name(&ev.user);
            if let Some(existing) = self.items.iter_mut().find(|q| {
                !q.manual && q.ev.priority == ev.priority && q.ev.gift_name == ev.gift_name
            }) {
                let mut names: Vec<String> =
                    existing.ev.user.split(", ").map(|n| n.to_string()).collect();
                if !names.iter().any(|n| n == &ev.user) {
                    names.push(ev.user.clone());
                }
                while names.len() > 4 {
                    names.remove(0);
                }
                existing.ev.user = names.join(", ");
                if !ev.avatar_url.is_empty() {
                    existing.ev.avatar_url = ev.avatar_url.clone();
                }
                existing.at = now;
                self.merged += 1;
                return true;
            }
        }
        if ev.priority == Priority::NewViewer {
            ev.user = safe_name(&ev.user);
            while self.join_arrivals.front()
                .map(|t| now.duration_since(*t) > Duration::from_secs(5))
                .unwrap_or(false)
            {
                self.join_arrivals.pop_front();
            }
            self.join_arrivals.push_back(now);
            let burst = self.join_arrivals.len() >= 3
                || self.join_batch_until.map(|t| now < t).unwrap_or(false);
            if burst {
                self.join_batch_until = Some(now + Duration::from_secs(5));
                // Fold every queued single join + this one into a
                // single batch greeting naming the latest four.
                let mut names: Vec<String> = Vec::new();
                let mut avatar = ev.avatar_url.clone();
                self.items.retain(|q| {
                    if !q.manual && q.ev.priority == Priority::NewViewer {
                        for n in q.ev.user.split(", ") {
                            if !names.iter().any(|x| x == n) {
                                names.push(n.to_string());
                            }
                        }
                        if avatar.is_empty() {
                            avatar = q.ev.avatar_url.clone();
                        }
                        false
                    } else {
                        true
                    }
                });
                if !names.iter().any(|n| n == &ev.user) {
                    names.push(ev.user.clone());
                }
                while names.len() > 4 {
                    names.remove(0);
                }
                ev.user = names.join(", ");
                ev.avatar_url = avatar;
                self.next_seq += 1;
                let seq = self.next_seq;
                self.insert_sorted(Queued {
                    at: now, seq, manual: false, batch: true, ev,
                });
                self.merged += 1;
                return self.enforce_caps(seq);
            }
            // Normal join: falls through as its own greeting.
        }
        // Repeat gift from the same viewer while the first is
        // still queued: one thanks for the total, re-ranked if
        // the total crosses the big-gift threshold, instead of
        // one utterance per tap.
        if ev.priority == Priority::Gift {
            if let Some(idx) = self.items.iter().position(|q| {
                !q.manual
                    && q.ev.priority == Priority::Gift
                    && user_key(&q.ev.user) == user_key(&ev.user)
                    && q.ev.gift_name.trim().eq_ignore_ascii_case(ev.gift_name.trim())
            }) {
                let mut q = self.items.remove(idx).unwrap();
                q.ev.gift_coins = q.ev.gift_coins.saturating_add(ev.gift_coins);
                if !ev.text.trim().is_empty() {
                    q.ev.text = ev.text.clone();
                }
                if !ev.avatar_url.is_empty() {
                    q.ev.avatar_url = ev.avatar_url.clone();
                }
                q.at = now;
                self.insert_sorted(q);
                self.merged += 1;
                return true;
            }
        }
        // A viewer's newer comment supersedes their queued older
        // one (correction/follow-up), so Adi AI answers them once,
        // fresh. A queued question survives later chatter from the
        // same viewer; only a newer question replaces it.
        if ev.priority == Priority::Comment {
            let new_q = is_question(&ev.text);
            let before = self.items.len();
            self.items.retain(|q| {
                q.manual
                    || q.ev.priority != Priority::Comment
                    || user_key(&q.ev.user) != user_key(&ev.user)
                    || (is_question(&q.ev.text) && !new_q)
            });
            self.dropped += (before - self.items.len()) as u64;
        }
        self.next_seq += 1;
        let seq = self.next_seq;
        self.insert_sorted(Queued { at: now, seq, manual: false, batch: false, ev });
        self.enforce_caps(seq)
    }
    /// Manual test comments always get through (repeat clicks too);
    /// only empty/profanity are refused, with the exact reason.
    /// They never expire, never supersede/merge, and caps never
    /// evict them: the operator asked for exactly this utterance.
    pub fn push_manual(&mut self, ev: Event, banned: &str) -> Result<(), &'static str> {
        let t = ev.text.trim();
        if t.is_empty() {
            return Err("empty");
        }
        if contains_bad(t, banned) {
            return Err("profanity");
        }
        self.next_seq += 1;
        let seq = self.next_seq;
        self.insert_sorted(Queued { at: Instant::now(), seq, manual: true, batch: false, ev });
        Ok(())
    }
    pub fn pop(&mut self) -> Option<Event> {
        self.pop_at(Instant::now())
    }
    fn pop_at(&mut self, now: Instant) -> Option<Event> {
        // Stale events are dropped here, never spoken late; the
        // next fresh event is returned in the same call so a
        // stale head cannot waste a speech slot.
        self.prune_stale(now);
        self.items.pop_front().map(|q| q.ev)
    }
    pub fn peek_priority(&self) -> Option<Priority> {
        self.peek_at(Instant::now())
    }
    fn peek_at(&self, now: Instant) -> Option<Priority> {
        self.items
            .iter()
            .find(|q| !Self::stale(q, now))
            .map(|q| q.ev.priority)
    }
    pub fn len(&self) -> usize {
        self.len_at(Instant::now())
    }
    fn len_at(&self, now: Instant) -> usize {
        self.items.iter().filter(|q| !Self::stale(q, now)).count()
    }
    pub fn clear(&mut self) {
        // New session: dedupe memory goes too, or toggling Adi AI
        // off/on inside 20 s would swallow the opening greeting
        // and fresh comments identical to the last session's.
        self.items.clear();
        self.join_arrivals.clear();
        self.join_batch_until = None;
        self.seen.clear();
        self.seen_pruned = None;
        self.dropped = 0;
        self.merged = 0;
    }
}

// ---- shared HUD state for the compositor ----

/// Which stage of the Pak Guru question card is on screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BoardPhase {
    #[default]
    Idle,
    Question,
    Answer,
}

/// What a tracked TTS utterance is for, so its real
/// Started/Finished/Failed events drive the right card stage.
#[derive(Clone, Debug, PartialEq)]
pub enum TtsRole {
    Question { generation: u64, display: String },
    Answer { generation: u64, display: String },
    /// Guru chatter/greeting/gift: subtitle only, no card.
    Subtitle { display: String },
    Plain,
}

/// Brief hold after the answer audio ends before the card
/// leaves and the next comment may start (1.0.45).
pub const BOARD_HOLD: Duration = Duration::from_millis(1800);
/// Last subtitle sentence lingers this long after speech ends.
pub const SUBTITLE_HOLD: Duration = Duration::from_millis(700);
/// Minimum time the full question card is readable, even when
/// the question audio itself is very short (kept from 1.0.44).
pub const BOARD_MIN_QUESTION: Duration = Duration::from_millis(2500);
/// If answer synthesis fails for good, the answer card stays
/// readable this long instead of vanishing mid-read.
pub const BOARD_FAILED_HOLD: Duration = Duration::from_millis(4000);
/// A question whose audio finished but whose answer never
/// arrived (brain failure / lost event) must not hold the
/// student framing forever (1.0.50, Adi: kamera stuck siswa).
pub const BOARD_QUESTION_STALE: Duration = Duration::from_secs(45);
/// Absolute cap for one card, whatever event was lost.
pub const BOARD_STALE_CAP: Duration = Duration::from_secs(240);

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
    /// Active persona key ("guru" = Pak Guru AI full scene from
    /// her pak-guru-ai.html; anything else = Adi AI head stage).
    pub persona: String,
    /// Pak Guru visual option: "klasik" (previous scene) or
    /// "siswa" (newer scene with student). Only picks the stage
    /// page + card styling; persona logic stays Guru either way.
    pub guru_visual: String,
    /// Scene reaction key for the Guru page (its own REAKSI keys:
    /// q join, t comment, 1..6 gifts) + sequence so each utterance
    /// triggers it exactly once. Empty = no reaction.
    pub reaction: String,
    pub speak_seq: u64,
    /// Chalkboard writing for the Guru scene: a question first
    /// shows the FULL question on the card while it is read and
    /// thought about, then flips to the FULL answer (1.0.44, no
    /// ellipsis truncation). Chatter leaves the default card.
    pub board_text: String,
    pub board_question: String,
    pub board_question_since: Option<Instant>,
    /// Audio-bound card state (1.0.45): the card flips from the
    /// full question to the full answer only when the question
    /// audio has really finished (or the answer audio starts),
    /// and the answer stays until its audio finishes plus a
    /// brief hold. No guessed-duration timer can hide it early.
    pub board_generation: u64,
    pub board_phase: BoardPhase,
    pub board_question_done: bool,
    pub board_flip_at: Option<Instant>,
    pub board_hold_until: Option<Instant>,
    /// Subtitle strip (1.0.45): the sentence being spoken right
    /// now, advanced by the measured duration of the real audio.
    pub subtitle_tts: u64,
    pub subtitle_source: String,
    pub subtitle_started: Option<Instant>,
    pub subtitle_dur: Duration,
    pub subtitle_hold_until: Option<Instant>,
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
    *poison_lock(&HUD) = Some(state);
}
pub fn hud() -> HudState {
    poison_lock(&HUD).clone().unwrap_or_default()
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
    /// Stage browser must stay at speaking cadence while the
    /// Pak Guru card is up (question -> student, answer ->
    /// teacher) and for the camera traverse back to the opening
    /// framing after the answer hold expires (1.0.53, Ximena:
    /// kamera stuck di siswa). Speaking/gift alone went idle
    /// between sentences, so eval + screencast ack slowed to
    /// idle rates mid-traverse and the shot never arrived.
    pub fn stage_active_at(&self, now: Instant) -> bool {
        // Pure card/traverse part; the caller ORs speaking/gift.
        if self.persona != "guru" {
            return false;
        }
        if self.board_stage_phase_at(now) != "idle" {
            return true;
        }
        // Traverse back: keep full cadence ~2 s past the hold.
        self.board_hold_until
            .map(|t| now < t + Duration::from_secs(2))
            .unwrap_or(false)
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

    // ---- Pak Guru card bound to real speech (1.0.45) ----
    // Every transition is generation-checked: an event or timer
    // belonging to an older question can never flip or hide the
    // card of a newer one.

    /// A new question takes the card: full question up from now,
    /// no expiry timer while it is read / thought about.
    pub fn board_begin_question(&mut self, generation: u64, question: &str, now: Instant) {
        self.board_generation = generation;
        self.board_phase = BoardPhase::Question;
        self.board_question = question.trim().to_string();
        self.board_text = String::new();
        self.board_question_since = Some(now);
        self.board_question_done = false;
        self.board_flip_at = None;
        self.board_hold_until = None;
    }

    /// The answer text is known (and its audio enqueued). The
    /// card stays on the question until the question audio has
    /// really finished; only then does it flip.
    pub fn board_set_answer(&mut self, generation: u64, answer: &str, now: Instant) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_text = answer.trim().to_string();
        if self.board_question_done {
            self.board_flip_at = Some(self.board_min_question_until(now));
        }
        true
    }

    fn board_min_question_until(&self, now: Instant) -> Instant {
        self.board_question_since
            .map(|t| t + BOARD_MIN_QUESTION)
            .unwrap_or(now)
            .max(now)
    }

    /// Question audio really finished: flip to the answer (after
    /// the minimum readable hold), never before.
    pub fn board_question_finished(&mut self, generation: u64, now: Instant) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_question_done = true;
        if !self.board_text.trim().is_empty() && self.board_phase == BoardPhase::Question {
            self.board_flip_at = Some(self.board_min_question_until(now));
        }
        true
    }

    /// Question audio failed for good after retries: keep the
    /// question card up; flip only when the answer is there.
    pub fn board_question_failed(&mut self, generation: u64, now: Instant) -> bool {
        self.board_question_finished(generation, now)
    }

    /// Answer audio started: the card must show the answer being
    /// spoken, so flip now even if the minimum question hold
    /// would run a little longer (speech wins over the timer).
    pub fn board_answer_started(&mut self, generation: u64) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_phase = BoardPhase::Answer;
        self.board_flip_at = None;
        true
    }

    /// Answer audio really finished: hold the full answer a
    /// brief moment, then the card may leave.
    pub fn board_answer_finished(&mut self, generation: u64, now: Instant) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_phase = BoardPhase::Answer;
        self.board_flip_at = None;
        self.board_hold_until = Some(now + BOARD_HOLD);
        true
    }

    /// Answer audio failed for good: the answer card stays
    /// readable instead of disappearing mid-read.
    pub fn board_answer_failed(&mut self, generation: u64, now: Instant) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_phase = BoardPhase::Answer;
        self.board_flip_at = None;
        self.board_hold_until = Some(now + BOARD_FAILED_HOLD);
        true
    }

    /// Muted path (no audio exists to bind to): flip/hold use
    /// the estimate, still generation-owned by this card.
    pub fn board_muted_answer(&mut self, generation: u64, answer: &str, now: Instant) -> bool {
        if generation != self.board_generation || self.board_phase == BoardPhase::Idle {
            return false;
        }
        self.board_text = answer.trim().to_string();
        let flip = self.board_min_question_until(now);
        self.board_phase = BoardPhase::Answer;
        self.board_flip_at = Some(flip);
        self.board_hold_until = Some(flip + speak_duration(answer) + BOARD_HOLD);
        true
    }

    /// Clear the card under a fresh generation (chatter/idle):
    /// late events from the previous card become no-ops.
    pub fn board_clear(&mut self, generation: u64) {
        self.board_generation = generation;
        self.board_phase = BoardPhase::Idle;
        self.board_question = String::new();
        self.board_text = String::new();
        self.board_question_since = None;
        self.board_question_done = false;
        self.board_flip_at = None;
        self.board_hold_until = None;
    }

    /// Failsafe (1.0.50): a card whose next event was lost can
    /// never pin the camera. Question audio done but no answer
    /// text for BOARD_QUESTION_STALE, or any card older than
    /// BOARD_STALE_CAP, clears to idle (opening framing). A
    /// question still being read / thought about within the
    /// bound and an answer still inside its hold are untouched.
    pub fn board_expire_stale(&mut self, now: Instant) -> bool {
        let Some(since) = self.board_question_since else {
            return false;
        };
        let age = now.duration_since(since);
        let stale = match self.board_phase {
            BoardPhase::Idle => false,
            BoardPhase::Question => {
                age > BOARD_STALE_CAP
                    || (self.board_question_done
                        && self.board_text.trim().is_empty()
                        && age > BOARD_QUESTION_STALE)
            }
            BoardPhase::Answer => {
                age > BOARD_STALE_CAP
                    && self
                        .board_hold_until
                        .map(|t| now >= t)
                        .unwrap_or(true)
            }
        };
        if stale {
            let generation = self.board_generation;
            self.board_clear(generation);
        }
        stale
    }

    /// Camera/mouth phase at `now` (1.0.50): question card up
    /// -> student, answer card up -> teacher, no card -> idle
    /// (opening framing). Derived from the card state machine
    /// itself, so the camera can never disagree with the card.
    pub fn board_stage_phase_at(&self, now: Instant) -> &'static str {
        if self.board_display_at(now).is_empty() {
            "idle"
        } else if self.board_is_answer_at(now) {
            "answer"
        } else {
            "question"
        }
    }

    /// Card text to show at `now`: full question while it is
    /// read/thought about, full answer while it is spoken plus
    /// the brief hold, empty (her default card) otherwise.
    pub fn board_display_at(&self, now: Instant) -> String {
        match self.board_phase {
            BoardPhase::Idle => String::new(),
            BoardPhase::Question => {
                let flip = !self.board_text.trim().is_empty()
                    && self.board_flip_at.map(|t| now >= t).unwrap_or(false);
                if flip {
                    guru_board_text(&self.board_text)
                } else {
                    guru_board_text(&self.board_question)
                }
            }
            BoardPhase::Answer => {
                if self.board_flip_at.map(|t| now < t).unwrap_or(false) {
                    // Muted path: question still in its read hold.
                    return guru_board_text(&self.board_question);
                }
                if self.board_hold_until.map(|t| now >= t).unwrap_or(false) {
                    String::new()
                } else {
                    guru_board_text(&self.board_text)
                }
            }
        }
    }

    /// True when the card currently shows the ANSWER (not the
    /// question): the siswa visual styles its card differently
    /// for answers (her own `jawab` card class).
    pub fn board_is_answer_at(&self, now: Instant) -> bool {
        if self.board_display_at(now).is_empty() {
            return false;
        }
        match self.board_phase {
            BoardPhase::Idle => false,
            BoardPhase::Question => {
                !self.board_text.trim().is_empty()
                    && self.board_flip_at.map(|t| now >= t).unwrap_or(false)
            }
            BoardPhase::Answer => {
                !self.board_flip_at.map(|t| now < t).unwrap_or(false)
            }
        }
    }

    // ---- Subtitle strip bound to real speech (1.0.45) ----

    /// Audio for `tts_id` started with this measured duration:
    /// subtitle sentences advance across exactly that span.
    pub fn subtitle_begin(
        &mut self,
        tts_id: u64,
        source: &str,
        now: Instant,
        duration: Duration,
    ) {
        self.subtitle_tts = tts_id;
        self.subtitle_source = source.trim().to_string();
        self.subtitle_started = Some(now);
        self.subtitle_dur = duration;
        self.subtitle_hold_until = None;
    }

    /// Audio finished: keep the last sentence a brief moment.
    pub fn subtitle_finish(&mut self, tts_id: u64, now: Instant) -> bool {
        if tts_id == 0 || tts_id != self.subtitle_tts {
            return false;
        }
        self.subtitle_hold_until = Some(now + SUBTITLE_HOLD);
        true
    }

    /// Audio failed: no subtitle for speech that never sounded.
    pub fn subtitle_fail(&mut self, tts_id: u64) -> bool {
        if tts_id == 0 || tts_id != self.subtitle_tts {
            return false;
        }
        self.subtitle_tts = 0;
        self.subtitle_source = String::new();
        self.subtitle_started = None;
        self.subtitle_hold_until = None;
        true
    }

    /// Subtitle sentence at `now` (empty before the audio starts
    /// and after the brief post-speech hold).
    pub fn subtitle_at(&self, now: Instant) -> String {
        let Some(started) = self.subtitle_started else {
            return String::new();
        };
        if self.subtitle_source.trim().is_empty() || now < started {
            return String::new();
        }
        let elapsed = now.duration_since(started);
        if elapsed <= self.subtitle_dur {
            return subtitle_chunk_at(&self.subtitle_source, elapsed, self.subtitle_dur);
        }
        match self.subtitle_hold_until {
            Some(until) if now < until => {
                subtitle_chunk_at(&self.subtitle_source, self.subtitle_dur, self.subtitle_dur)
            }
            _ => String::new(),
        }
    }
}

/// Subtitle chunks: one sentence at a time; a very long sentence
/// is split at commas / word bounds so the strip stays readable.
/// Chunk timing is proportional to chunk length across the
/// MEASURED audio duration (honest limit: the neural voice does
/// not return per-word timestamps here, so sync is per sentence
/// over the real total, not per word).
pub fn subtitle_chunks(text: &str) -> Vec<String> {
    const MAX: usize = 84;
    let mut out: Vec<String> = Vec::new();
    for part in text.split_inclusive(['.', '!', '?', '\n']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.chars().count() <= MAX {
            out.push(part.to_string());
            continue;
        }
        // Long sentence: comma pieces, then word packing.
        let mut cur = String::new();
        for piece in part.split_inclusive([',', ';']) {
            for word in piece.split_whitespace() {
                if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > MAX {
                    out.push(std::mem::take(&mut cur));
                }
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(word);
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
    }
    if out.is_empty() && !text.trim().is_empty() {
        out.push(text.trim().to_string());
    }
    out
}

/// The subtitle chunk sounding at `elapsed` of `duration`.
pub fn subtitle_chunk_at(text: &str, elapsed: Duration, duration: Duration) -> String {
    let chunks = subtitle_chunks(text);
    if chunks.is_empty() {
        return String::new();
    }
    if duration.is_zero() {
        return chunks.into_iter().next().unwrap_or_default();
    }
    let total: usize = chunks.iter().map(|c| c.chars().count().max(1)).sum();
    let target = (elapsed.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0)
        * total as f64;
    let mut acc = 0usize;
    for chunk in &chunks {
        acc += chunk.chars().count().max(1);
        if target < acc as f64 {
            return chunk.clone();
        }
    }
    chunks.into_iter().last().unwrap_or_default()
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
static GEMINI_STATUS: Mutex<String> = Mutex::new(String::new());
static GEMINI_MODEL: Mutex<String> = Mutex::new(String::new());
/// Live Gemini attempt status for the panel ("mencoba ulang…"),
/// so a slow connection never looks like silent death.
pub fn gemini_status() -> String {
    poison_lock(&GEMINI_STATUS).clone()
}
/// Model that PROVED it can answer (non-empty text received,
/// 1.0.41). Empty until then — never claim the first list entry
/// as "active" before any reply actually arrived.
pub fn gemini_active_model() -> String {
    poison_lock(&GEMINI_MODEL).clone()
}
fn set_gemini_status(s: String) {
    *poison_lock(&GEMINI_STATUS) = s;
}
fn claim_gemini_model(model: &str) {
    *poison_lock(&GEMINI_MODEL) = model.to_string();
}

// ---- Gemini stability budget (1.0.41) ----
// One utterance gets ONE total deadline. Before this, 5 models x
// 3 retries x every saved key could stall speech for minutes.
pub const GEMINI_DEADLINE: Duration = Duration::from_secs(12);
pub const GEMINI_MAX_MODELS: usize = 2;
pub const GEMINI_MAX_KEYS: usize = 2;
/// Per-attempt socket budget cap, so a hanging attempt still
/// leaves room for one fallback inside the total deadline.
pub const GEMINI_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(6);
/// Network failures open a short circuit breaker instead of
/// rotating every key into the same dead network.
pub const GEMINI_BREAKER_COOLDOWN: Duration = Duration::from_secs(15);
static GEMINI_BREAKER_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

fn gemini_breaker_open() -> bool {
    poison_lock(&GEMINI_BREAKER_UNTIL)
        .map(|until| Instant::now() < until)
        .unwrap_or(false)
}
fn gemini_breaker_trip() {
    *poison_lock(&GEMINI_BREAKER_UNTIL) = Some(Instant::now() + GEMINI_BREAKER_COOLDOWN);
}
fn gemini_breaker_clear() {
    *poison_lock(&GEMINI_BREAKER_UNTIL) = None;
}

// ---- Gemini generation guard (for main.rs wiring) ----
// A reply that arrives after the utterance was superseded
// (co-host stopped/disabled, newer event took over) is stale
// and must be dropped, never spoken. main.rs: capture
// `let gen = cohost::gemini_generation_next();` when spawning,
// send `(gen, result)` back, and on receipt only deliver when
// `cohost::gemini_generation_is_current(gen)`; call
// `cohost::gemini_generation_invalidate()` on stop/disable.
static GEMINI_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn gemini_generation_next() -> u64 {
    GEMINI_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}
pub fn gemini_generation_current() -> u64 {
    GEMINI_GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}
pub fn gemini_generation_is_current(gen: u64) -> bool {
    gen != 0 && gen == gemini_generation_current()
}
pub fn gemini_generation_invalidate() {
    GEMINI_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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

/// Failure classes that decide retry/rotation (1.0.41). Empty or
/// safety-blocked answers are NOT retryable: another key/model
/// would burn the deadline for the same refusal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GeminiFail {
    /// DNS/connect/TLS/read failure: breaker, no key rotation.
    Network,
    /// Empty text, safety block, unparseable body: stop at once.
    NonRetryable,
    /// 400/401/403: this key is bad, next key may work.
    BadKey,
    /// 404: model retired, next model on the same key.
    ModelGone,
    /// 429: quota for this key+model, other combos may work.
    Quota,
    /// 5xx / high demand: next model; keys share the outage.
    Server,
    /// Anything else: stop.
    Other,
}
pub fn gemini_fail_class(err: &str) -> GeminiFail {
    let l = err.to_lowercase();
    if l.contains("menjawab kosong")
        || l.contains("safety")
        || l.contains("diblokir")
        || l.contains("blocked")
        || l.contains("respons gemini tidak terbaca")
    {
        GeminiFail::NonRetryable
    } else if err.starts_with("HTTP 400")
        || err.starts_with("HTTP 401")
        || err.starts_with("HTTP 403")
    {
        GeminiFail::BadKey
    } else if err.starts_with("HTTP 404") {
        GeminiFail::ModelGone
    } else if err.starts_with("HTTP 429") {
        GeminiFail::Quota
    } else if err.starts_with("HTTP 5") || l.contains("high demand") {
        GeminiFail::Server
    } else if err.starts_with("HTTP ") {
        GeminiFail::Other
    } else {
        GeminiFail::Network
    }
}

fn gemini_call_model(
    key: &str,
    model: &str,
    prompt: &str,
    max_tokens: u32,
    budget: Duration,
) -> Result<String, String> {
    let body = serde_json::json!({
        "contents": [{"parts": [{"text": prompt}]}],
        "generationConfig": {"maxOutputTokens": max_tokens, "temperature": 0.7}
    })
    .to_string();
    let resp = crate::platform::https_request_pooled_timeout(
        "POST",
        "generativelanguage.googleapis.com",
        &format!("/v1beta/models/{model}:generateContent"),
        &[
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/json".into()),
            ("User-Agent".into(), "AdiStudio/1.0.41 (+https://github.com/0xAstrophile/AdiStudio)".into()),
            ("x-goog-api-key".into(), key.to_string()),
        ],
        Some(body.as_bytes()),
        budget,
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
    let v: serde_json::Value = serde_json::from_slice(&resp.body)
        .map_err(|_| "Respons Gemini tidak terbaca".to_string())?;
    // Safety blocks arrive as HTTP 200 with no candidate text;
    // classify them non-retryable instead of rotating keys.
    let block = v["promptFeedback"]["blockReason"].as_str().unwrap_or("");
    let finish = v["candidates"][0]["finishReason"].as_str().unwrap_or("");
    if !block.is_empty() || matches!(finish, "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT") {
        return Err(format!(
            "Gemini memblokir jawaban (safety: {})",
            if block.is_empty() { finish } else { block }
        ));
    }
    // Join every text part, not just the first.
    let text: String = v["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
        .trim()
        .to_string();
    if text.is_empty() {
        Err("Gemini menjawab kosong".into())
    } else {
        // NOTE: active model is claimed by the caller only after
        // this proven text survives trimming (1.0.41).
        Ok(text)
    }
}

/// Bounded Gemini attempt engine (1.0.41), pure over the call
/// closure so limits are unit-tested without network:
/// - total `deadline` for the whole utterance;
/// - at most GEMINI_MAX_KEYS keys x GEMINI_MAX_MODELS models;
/// - network error: one fast retry on the SAME key+model only
///   when it failed quickly (stale pooled socket), otherwise
///   stop — never rotate keys into a dead network;
/// - empty/safety: stop immediately, non-retryable.
/// Returns (reply, key index that answered, model that answered).
pub fn gemini_attempts<F>(
    keys: &[String],
    start: usize,
    deadline: Instant,
    mut call: F,
) -> Result<(String, usize, String), String>
where
    F: FnMut(&str, &str, Duration) -> Result<String, String>,
{
    if keys.is_empty() {
        return Err("tidak ada API key".into());
    }
    let models = &GEMINI_MODELS[..GEMINI_MAX_MODELS.min(GEMINI_MODELS.len())];
    let mut last_err = String::new();
    let mut network_retried = false;
    'keys: for key_step in 0..keys.len().min(GEMINI_MAX_KEYS) {
        let key_idx = (start + key_step) % keys.len();
        for model in models {
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining < Duration::from_millis(400) {
                    return Err(if last_err.is_empty() {
                        "Gemini melewati batas waktu 12 detik".into()
                    } else {
                        last_err
                    });
                }
                let budget = remaining.min(GEMINI_ATTEMPT_TIMEOUT);
                let attempt_started = Instant::now();
                match call(&keys[key_idx], model, budget) {
                    Ok(reply) if !reply.trim().is_empty() => {
                        return Ok((reply, key_idx, model.to_string()));
                    }
                    Ok(_) => return Err("Gemini menjawab kosong".into()),
                    Err(e) => match gemini_fail_class(&e) {
                        GeminiFail::NonRetryable | GeminiFail::Other => return Err(e),
                        GeminiFail::Network => {
                            // Fast failure = likely a stale pooled
                            // connection: one fresh retry, same
                            // key+model. Slow failure = real
                            // network trouble: stop here (breaker
                            // is tripped by the caller).
                            if !network_retried
                                && attempt_started.elapsed() < Duration::from_secs(2)
                            {
                                network_retried = true;
                                continue;
                            }
                            return Err(e);
                        }
                        GeminiFail::BadKey => {
                            last_err = e;
                            continue 'keys;
                        }
                        GeminiFail::ModelGone | GeminiFail::Server => {
                            last_err = e;
                            break; // next model, same key
                        }
                        GeminiFail::Quota => {
                            last_err = e;
                            break; // next model, then next key
                        }
                    },
                }
            }
        }
        // Both models failed on this key. Only quota/bad-key
        // failures can heal on another key; a retired model or a
        // server outage is shared by every key.
        match gemini_fail_class(&last_err) {
            GeminiFail::Quota | GeminiFail::BadKey => continue,
            _ => break,
        }
    }
    Err(if last_err.is_empty() {
        "Gemini tidak menjawab".into()
    } else {
        last_err
    })
}

/// One Gemini reply on ONE key, bounded by the same deadline /
/// model limits (key-test path; bypasses the breaker because the
/// user explicitly asked to probe this key).
pub fn gemini_reply(key: &str, prompt: &str) -> Result<String, String> {
    gemini_reply_budget(key, prompt, 80, 220)
}
pub fn gemini_reply_budget(key: &str, prompt: &str, max_tokens: u32, max_chars: usize) -> Result<String, String> {
    let keys = vec![key.to_string()];
    set_gemini_status(format!("Menghubungi Gemini ({})…", GEMINI_MODELS[0]));
    let result = gemini_attempts(&keys, 0, Instant::now() + GEMINI_DEADLINE, |k, model, budget| {
        gemini_call_model(k, model, prompt, max_tokens, budget)
    });
    set_gemini_status(String::new());
    match result {
        Ok((reply, _, model)) => {
            let trimmed = trim_reply(&reply, max_chars);
            if trimmed.is_empty() {
                return Err("Gemini menjawab kosong".into());
            }
            claim_gemini_model(&model);
            gemini_breaker_clear();
            Ok(trimmed)
        }
        Err(e) => Err(concise_gemini_error(&e)),
    }
}

/// 404 retired, 429 quota, 5xx/high-demand: another model may answer.
pub fn model_fallback_worthy(err: &str) -> bool {
    matches!(
        gemini_fail_class(err),
        GeminiFail::ModelGone | GeminiFail::Quota | GeminiFail::Server
    )
}

/// One short human line for the panel, never raw Google soup.
/// Wording matches the bounded attempts (1.0.41): at most
/// 2 models x 2 keys inside ~12 s, not "all keys".
pub fn concise_gemini_error(err: &str) -> String {
    if err.starts_with("HTTP 503") || err.to_lowercase().contains("high demand") {
        "Gemini lagi penuh (503), model cadangan juga penuh. Coba lagi sebentar lagi.".into()
    } else if err.starts_with("HTTP 429") {
        "Kuota Gemini habis di key/model yang dicoba. Tunggu reset atau tambah key.".into()
    } else if err.starts_with("HTTP 404") {
        "Model Gemini tidak tersedia, cadangan juga gagal.".into()
    } else if err.len() > 140 {
        format!("{}…", err.chars().take(140).collect::<String>())
    } else { err.to_string() }
}

/// True when a Gemini failure means "another KEY may answer":
/// quota/limit (429) or bad/revoked key (400/401/403). Network
/// and 5xx failures are shared by all keys (1.0.41) and must
/// not rotate.
pub fn key_exhausted(err: &str) -> bool {
    matches!(
        gemini_fail_class(err),
        GeminiFail::Quota | GeminiFail::BadKey
    )
}

/// Round-robin over the key list starting at `start`, bounded to
/// GEMINI_MAX_KEYS keys; a limited/bad key hands over to the next
/// one. Returns (reply, key index that answered). Pure over the
/// call closure so it is unit-tested without network.
pub fn try_keys_rotating<F>(keys: &[String], start: usize, mut call: F) -> Result<(String, usize), String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    if keys.is_empty() {
        return Err("tidak ada API key".into());
    }
    let mut last_err = String::new();
    for step in 0..keys.len().min(GEMINI_MAX_KEYS) {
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
/// Bounded (1.0.41): ~12 s total, max 2 keys x 2 models, network
/// failure trips a short circuit breaker instead of rotating.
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
    if gemini_breaker_open() {
        return Err(
            "Koneksi ke Google lagi gangguan (circuit breaker), coba lagi sebentar.".into(),
        );
    }
    let start = KEY_CURSOR.load(std::sync::atomic::Ordering::Relaxed) % keys.len();
    set_gemini_status(format!("Menghubungi Gemini ({})…", GEMINI_MODELS[0]));
    let result = gemini_attempts(
        &keys,
        start,
        Instant::now() + GEMINI_DEADLINE,
        |key, model, budget| gemini_call_model(key, model, prompt, max_tokens, budget),
    );
    set_gemini_status(String::new());
    match result {
        Ok((reply, used, model)) => {
            let trimmed = trim_reply(&reply, max_chars);
            if trimmed.is_empty() {
                return Err("Gemini menjawab kosong".into());
            }
            // Only now, with proven text, claim model + key.
            claim_gemini_model(&model);
            gemini_breaker_clear();
            KEY_CURSOR.store(used + 1, std::sync::atomic::Ordering::Relaxed);
            Ok((trimmed, masked_key(&keys[used]), used + 1, keys.len()))
        }
        Err(e) => {
            if gemini_fail_class(&e) == GeminiFail::Network {
                gemini_breaker_trip();
            }
            Err(concise_gemini_error(&e))
        }
    }
}

/// Prove one key is alive with a tiny real generateContent call.
pub fn test_gemini_key(key: &str) -> Result<String, String> {
    gemini_reply(key, "Balas satu kata saja: siap")
}

/// Gift-goal coins for one gift event (1.0.41): unknown diamond
/// value (0) contributes ZERO coins — never invent 1 coin per
/// gift. main.rs must use this instead of its `else gift_count`
/// fallback when tallying `cohost_gift_coins`.
pub fn gift_goal_coins(diamond_count: u64, gift_count: u64) -> u64 {
    diamond_count.saturating_mul(gift_count.max(1))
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
    fn greetings_vary_and_never_repeat_back_to_back() {
        // Ximena 02:52: join greetings were the same template.
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        let names = ["Rina","Budi","Sari","Dewi","Agus","Putri","Rudi","Maya","Eko","Lala",
                     "Fajar","Nina","Dodi","Tari","Yoga","Intan","Rian","Sinta","Bagus","Wulan",
                     "Hendra","Ratih","Galih","Mega"];
        let mut prev = String::new();
        let mut seen = std::collections::HashSet::new();
        for n in names {
            let r = b.reply(&ev(n, "", Priority::NewViewer)).unwrap();
            assert!(r.contains(n), "{r}");
            let skel = skeleton(&r, n, "");
            assert_ne!(skel, prev, "same join greeting twice in a row: {r}");
            prev = skel.clone();
            seen.insert(skel);
            b.remember(&ev(n, "", Priority::NewViewer), &r);
        }
        assert!(seen.len() >= 16, "join bank too small: {} unique", seen.len());
        // Returning viewer gets returning lines, also varied.
        let mut prev = String::new();
        for _ in 0..6 {
            let r = b.reply(&ev("Rina", "", Priority::NewViewer)).unwrap();
            let skel = skeleton(&r, "Rina", "");
            assert_ne!(skel, prev, "returning greeting repeated: {r}");
            prev = skel;
            b.remember(&ev("Rina", "", Priority::NewViewer), &r);
        }
        // Follow/share/like/gift: no back-to-back repeats either.
        for kind in ["follow", "share", "like"] {
            let mut prev = String::new();
            let mut uniq = std::collections::HashSet::new();
            for n in ["Ani","Bambang","Citra","Dedi","Eka","Fitri","Gilang","Hani"] {
                let e = Event { gift_name: kind.into(), ..ev(n, "", Priority::Social) };
                let r = b.reply(&e).unwrap();
                let skel = skeleton(&r, n, "");
                assert_ne!(skel, prev, "{kind} repeated: {r}");
                prev = skel.clone(); uniq.insert(skel);
                b.remember(&e, &r);
            }
            assert!(uniq.len() >= 6, "{kind} bank too small: {}", uniq.len());
        }
        let mut prev = String::new();
        let mut uniq = std::collections::HashSet::new();
        for n in ["Ani","Bambang","Citra","Dedi","Eka","Fitri","Gilang","Hani"] {
            let e = Event { gift_name: "Rose".into(), ..ev(n, "", Priority::Gift) };
            let r = b.reply(&e).unwrap();
            assert!(r.contains(n) && r.contains("Rose"), "{r}");
            let skel = skeleton(&r, n, "Rose");
            assert_ne!(skel, prev, "gift thanks repeated: {r}");
            prev = skel.clone(); uniq.insert(skel);
            b.remember(&e, &r);
        }
        assert!(uniq.len() >= 6, "gift bank too small: {}", uniq.len());
    }
    #[test]
    fn learned_gemini_greetings_grow_local_bank() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        let join = ev("Rina", "", Priority::NewViewer);
        b.learn_from_gemini(&join, "Wih Rina nongol nih, duduk sini, ceritain harimu dong!");
        assert_eq!(b.learned_count(), 1);
        // Same skeleton learned twice is not duplicated.
        b.learn_from_gemini(&ev("Budi", "", Priority::NewViewer),
                            "Wih Budi nongol nih, duduk sini, ceritain harimu dong!");
        assert_eq!(b.learned_count(), 1);
        // Served to a new viewer with their name filled in.
        let r = b.learned_reply(&ev("Sari", "", Priority::NewViewer)).unwrap();
        assert!(r.contains("Sari") && !r.contains("Rina"), "{r}");
        // Not served again immediately (anti-repeat), and never for
        // a kind with nothing learned.
        assert!(b.learned_reply(&ev("Dewi", "", Priority::NewViewer)).is_none());
        assert!(b.learned_reply(&ev("Dewi", "halo", Priority::Comment)).is_none());
    }
    #[test]
    fn gemini_prompt_forbids_repeating_greetings() {
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        let e1 = ev("Rina", "", Priority::NewViewer);
        b.remember(&e1, "Halo Rina, selamat datang di LIVE!");
        let p = b.gemini_prompt(&ev("Budi", "", Priority::NewViewer));
        assert!(p.contains("JANGAN ulangi"), "{p}");
        assert!(p.contains("tidak template"), "{p}");
        assert!(p.contains("baru pertama masuk"), "{p}");
        // Returning viewer context reaches the prompt.
        let p2 = b.gemini_prompt(&e1);
        assert!(p2.contains("balik lagi") && p2.contains("teman lama"), "{p2}");
    }

    #[test]
    fn guru_persona_added_old_personas_kept() {
        // Teacher preset joins, existing personas untouched.
        for (p, key) in [(Persona::AdiAi, "adi-ai"), (Persona::Penyayang, "penyayang"),
                         (Persona::Penjilat, "penjilat"), (Persona::Sarjana, "sarjana"),
                         (Persona::Peramal, "peramal"), (Persona::Guru, "guru")] {
            assert_eq!(p.as_str(), key);
            assert_eq!(Persona::from_str(key), p);
        }
        assert!(Persona::Guru.label().contains("Guru"));
        assert!(Persona::Guru.default_text().contains("SD, SMP, dan SMA"));
        assert_eq!(Persona::AdiAi.default_text(), DEFAULT_PERSONA_TEXT);
        assert!(Persona::is_known_default_text(DEFAULT_PERSONA_TEXT));
        assert!(Persona::is_known_default_text(TEACHER_PERSONA_TEXT));
        assert!(!Persona::is_known_default_text("persona editan sendiri"));
        // Prompt carries the teaching rules + a bit more room.
        let mut b = Brain::new(Persona::Guru, "Adi AI", "", "");
        b.set_persona_text(TEACHER_PERSONA_TEXT);
        let q = ev("Rina", "kak kenapa kentut bau?", Priority::Comment);
        let p = b.gemini_prompt(&q);
        assert!(p.contains("Cara mengajar wajib"), "{p}");
        assert!(p.contains("langsung ke inti"), "{p}");
        assert!(p.contains("jangan muter-muter"), "{p}");
        assert!(Persona::Guru.default_text().contains("tidak bertele-tele"));
        assert!(p.contains("Jangan mengarang"), "{p}");
        assert!(p.contains("MAKSIMAL 3 kalimat pendek dan 320 karakter"), "{p}");
        // Offline template still answers playful science honestly.
        let r = b.reply(&q).unwrap();
        assert!(r.contains("Rina") && r.contains("bakteri"), "{r}");
        let r2 = b.reply(&ev("Budi", "kenapa langit biru?", Priority::Comment)).unwrap();
        assert!(r2.contains("dihamburkan"), "{r2}");
        // Guru name is automatic; older personas keep ADI AI.
        assert_eq!(b.name, "Pak Guru AI");
        assert_eq!(display_name(Persona::Guru, "Adi AI"), "Pak Guru AI");
        assert_eq!(display_name(Persona::AdiAi, "Adi AI"), "Adi AI");
        let opening = b.reply(&ev("", "__opening__", Priority::Idle)).unwrap();
        assert!(opening.contains("Pak Guru AI") && opening.contains("selamat datang"), "{opening}");
    }


    #[test]
    fn guru_comment_kinds_get_matching_replies() {
        use CommentKind::*;
        assert_eq!(classify_comment("kenapa langit biru?"), MaterialQuestion);
        assert_eq!(classify_comment("tolong jelaskan fotosintesis"), MaterialQuestion);
        assert_eq!(classify_comment("pak guru lagi apa?"), Question);
        assert_eq!(classify_comment("halo pak guru"), Greeting);
        assert_eq!(classify_comment("selamat malam pak"), Greeting);
        assert_eq!(classify_comment("wkwk pak guru lucu banget"), Joke);
        assert_eq!(classify_comment("aku kelas 4 dari Cirebon"), Statement);
        assert_eq!(classify_comment("cek profilku follow back ya"), Spam);
        assert_eq!(classify_comment("halo halo halo halo halo"), Spam);
        assert_eq!(classify_comment("halo pak, kenapa kentut bau?"), MaterialQuestion);

        let mut b = Brain::new(Persona::Guru, "Adi AI", "", "");
        b.set_persona_text(TEACHER_PERSONA_TEXT);
        // Greeting: short, username, correct Jakarta time, no PR.
        let r = b.reply(&ev("Rina", "halo pak guru", Priority::Comment)).unwrap();
        assert!(r.contains("Rina") && r.chars().count() <= 140, "{r}");
        assert!(!r.to_ascii_lowercase().contains("pr"), "{r}");
        for d in ["pagi", "siang", "sore", "malam"] {
            if r.to_ascii_lowercase().contains(&format!("selamat {d}")) {
                assert_eq!(d, jakarta_daypart(), "{r}");
            }
        }
        // Joke connects, statement acknowledged, spam ignored.
        let r = b.reply(&ev("Budi", "wkwk lucu banget pak", Priority::Comment)).unwrap();
        assert!(r.contains("Budi"), "{r}");
        let r = b.reply(&ev("Sari", "aku kelas 4 dari Cirebon", Priority::Comment)).unwrap();
        assert!(r.contains("Sari"), "{r}");
        assert!(b.reply(&ev("Spam", "cek profilku follow back", Priority::Comment)).is_none());
        // Budgets + prompt shape follow the kind.
        assert_eq!(b.budget_for(&ev("Rina", "halo pak", Priority::Comment)).0, 1);
        assert_eq!(b.budget_for(&ev("Rina", "kenapa langit biru?", Priority::Comment)).0, 3);
        let p = b.gemini_prompt(&ev("Rina", "halo pak guru", Priority::Comment));
        assert!(p.contains("tergolong sapaan") && p.contains("jangan mengajar"), "{p}");
        assert!(p.contains("bukan tugas atau PR"), "{p}");
        assert!(p.contains(&format!("selamat {}", jakarta_daypart())), "{p}");
        let p = b.gemini_prompt(&ev("Rina", "wkwk lucu pak", Priority::Comment));
        assert!(p.contains("tergolong candaan"), "{p}");
        // Queue drops spam, material question jumps chatter.
        let mut q = Queue::new();
        assert!(!q.push(ev("Spam", "klik link di bio", Priority::Comment), ""));
        assert!(q.push(ev("Budi", "halo pak", Priority::Comment), ""));
        assert!(q.push(ev("Rina", "kenapa langit biru?", Priority::Comment), ""));
        assert_eq!(q.pop().unwrap().user, "Rina");
    }

    #[test]
    fn jakarta_daypart_boundaries() {
        assert_eq!(jakarta_daypart_for_hour(4), "pagi");
        assert_eq!(jakarta_daypart_for_hour(10), "pagi");
        assert_eq!(jakarta_daypart_for_hour(11), "siang");
        assert_eq!(jakarta_daypart_for_hour(14), "siang");
        assert_eq!(jakarta_daypart_for_hour(15), "sore");
        assert_eq!(jakarta_daypart_for_hour(17), "sore");
        assert_eq!(jakarta_daypart_for_hour(18), "malam");
        assert_eq!(jakarta_daypart_for_hour(23), "malam");
        assert_eq!(jakarta_daypart_for_hour(0), "malam");
        assert_eq!(jakarta_daypart_for_hour(3), "malam");
        // Join greeting: time-correct, username, never a PR task.
        let mut b = Brain::new(Persona::Guru, "Adi AI", "", "");
        let r = b.reply(&ev("Rina", "", Priority::NewViewer)).unwrap();
        assert!(r.contains("Rina"), "{r}");
        assert!(r.contains(&jakarta_greeting()) || r.contains(jakarta_daypart()), "{r}");
        let low = r.to_ascii_lowercase();
        assert!(!low.contains("pr") && !low.contains("tugas"), "{r}");
        for d in ["pagi", "siang", "sore", "malam"] {
            if low.contains(&format!("selamat {d}")) {
                assert_eq!(d, jakarta_daypart(), "{r}");
            }
        }
    }


    #[test]
    fn normal_joins_greeted_one_by_one_burst_batches() {
        let t0 = Instant::now();
        // Normal pace: separate greetings, username each.
        let mut q = Queue::new();
        assert!(q.push_at(ev("Rina", "", Priority::NewViewer), "", t0));
        assert!(q.push_at(ev("Budi", "", Priority::NewViewer), "",
            t0 + Duration::from_secs(6)));
        assert_eq!(q.pop_at(t0 + Duration::from_secs(7)).unwrap().user, "Rina");
        assert_eq!(q.pop_at(t0 + Duration::from_secs(7)).unwrap().user, "Budi");
        // Burst: 4 joins inside a second = one batch greeting.
        let mut q = Queue::new();
        for (i, n) in ["Rina", "Budi", "Sari", "Dewi"].iter().enumerate() {
            assert!(q.push_at(ev(n, "", Priority::NewViewer), "",
                t0 + Duration::from_millis(200 * i as u64)));
        }
        assert_eq!(q.len_at(t0 + Duration::from_secs(1)), 1);
        let batch = q.pop_at(t0 + Duration::from_secs(1)).unwrap();
        assert!(batch.user.contains("Rina") && batch.user.contains("Dewi"),
            "{}", batch.user);
        // Questions jump queued join greetings.
        let mut q = Queue::new();
        assert!(q.push_at(ev("Rina", "", Priority::NewViewer), "", t0));
        assert!(q.push_at(ev("Budi", "kenapa langit biru?", Priority::Comment), "", t0));
        assert_eq!(q.pop_at(t0).unwrap().user, "Budi");
        assert_eq!(q.pop_at(t0).unwrap().user, "Rina");
    }


    #[test]
    fn jakarta_datetime_label_is_accurate() {
        // Monday 28 Dec 2026 20:56 WIB: never "malming".
        assert_eq!(jakarta_datetime_label_at(1798466174),
            "Senin, 28 Desember 2026 pukul 20.56 WIB");
        assert_eq!(jakarta_datetime_label_at(1767200400),
            "Kamis, 1 Januari 2026 pukul 00.00 WIB");
        let mut b = Brain::new(Persona::Guru, "Adi AI", "", "");
        b.set_persona_text(TEACHER_PERSONA_TEXT);
        let p = b.gemini_prompt(&ev("Rina", "kenapa langit biru?", Priority::Comment));
        assert!(p.contains("waktu Asia/Jakarta"), "{p}");
        assert!(p.contains("jangan bilang malming"), "{p}");
        assert!(p.contains("bercanda ringan"), "{p}");
        assert!(p.contains("fakta, angka, dan inti jawaban tetap benar"), "{p}");
    }

    #[test]
    fn guru_scene_is_her_complete_page_not_a_head() {
        // Her pak-guru-ai.html is a whole classroom scene: board,
        // panel, reactions. Embedded verbatim + bridge only.
        assert!(GURU_HTML.contains("<title>Pak Guru AI</title>"));
        assert!(GURU_HTML.contains("id=\"kartu\"") && GURU_HTML.contains("id=\"kq\"")
            && GURU_HTML.contains("id=\"nama\"") && GURU_HTML.contains("TANYA PAK GURU"));
        assert!(GURU_HTML.contains("mulaiAksi") && GURU_HTML.contains("REAKSI"));
        // Offline: the only URL is three.js's XHTML namespace id.
        assert_eq!(GURU_HTML.matches("http").count(), GURU_HTML.matches("http://www.w3.org/1999/xhtml").count());
        assert!(GURU_HTML.contains("http://www.w3.org/1999/xhtml"));
        let page = stage_page_html("guru");
        let cut = GURU_HTML.rfind("</body>").unwrap();
        assert!(page.starts_with(&GURU_HTML[..cut]),
            "her scene embedded byte-identical before the bridge");
        assert!(page.contains("#panel{display:none!important}"),
            "control panel hidden from stream");
        // Ryzen 3 performance bridge, visual unchanged.
        assert!(page.contains("(minGap||40)"), "render capped at capture fps");
        assert!(page.contains("L.shadow.mapSize.set(1024,1024)"));
        assert!(page.contains("matrixAutoUpdate=false"));
        // Other personas keep her Adi AI head page.
        assert!(stage_page_html("adi-ai").contains("ai-host") || stage_page_html("adi-ai").len() > 1_000_000);
        assert_ne!(stage_page_html("guru"), stage_page_html("adi-ai"));
        // Card: full question/answer, never ellipsis-truncated.
        assert_eq!(guru_board_text(""), "");
        let long = "Kenapa langit berwarna biru padahal cahaya matahari putih dan apa hubungannya dengan hamburan cahaya di atmosfer bumi kita";
        assert_eq!(guru_board_text(long), long);
        assert!(!guru_board_text(long).contains('…'));
        // Bridge must not reset her camera (detak turun fix).
        assert!(!page[cut..].contains("ukuran()"),
            "bridge ukuran() resets camera");
    }

    #[test]
    fn guru_siswa_visual_is_added_option_old_scene_kept() {
        // 1.0.47: Adi's pak-guru-ai__8.html (teacher + student)
        // is an ADDED selectable visual; the previous scene
        // stays byte-identical and selectable as klasik.
        assert!(GURU_SISWA_HTML.contains("<title>Pak Guru AI</title>"));
        assert!(GURU_SISWA_HTML.contains("id=\"jawab\"")
            && GURU_SISWA_HTML.contains("id=\"nf\"")
            && GURU_SISWA_HTML.contains("siswaBicara")
            && GURU_SISWA_HTML.contains("kartu\").classList.add(\"jawab\")"));
        // Offline: only three.js XHTML namespace + his https:
        // photo-URL check regex, no network loads.
        assert_eq!(GURU_SISWA_HTML.matches("http").count(),
            GURU_SISWA_HTML.matches("http://www.w3.org/1999/xhtml").count() + 1);
        assert!(GURU_SISWA_HTML.contains("/^https:/"));
        let page = stage_page_html("guru-siswa");
        let cut = GURU_SISWA_HTML.rfind("</body>").unwrap();
        assert!(page.starts_with(&GURU_SISWA_HTML[..cut]),
            "his new scene embedded byte-identical before the bridge");
        assert!(page.contains("#panel{display:none!important}"));
        assert!(page.contains("classList.toggle('jawab'"),
            "bridge drives his answer card styling");
        // Old scene untouched and still the klasik page.
        assert!(!GURU_HTML.contains("siswaBicara"));
        assert_ne!(stage_page_html("guru"), stage_page_html("guru-siswa"));
        assert_eq!(stage_key("guru", "klasik"), "guru");
        assert_eq!(stage_key("guru", "siswa"), "guru-siswa");
        assert_eq!(stage_key("adi-ai", "siswa"), "adi-ai");
        // Card phase: question first, answer after flip.
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.board_begin_question(7, "Kenapa langit biru?", t0);
        assert!(!hud.board_is_answer_at(t0));
        hud.board_set_answer(7, "Karena hamburan cahaya.", t0);
        hud.board_question_finished(7, t0);
        assert!(hud.board_is_answer_at(t0 + BOARD_MIN_QUESTION));
    }

    #[test]
    fn guru_mouth_and_camera_follow_question_answer_idle() {
        // 1.0.49 (Adi): mulut harus ngucap; kamera ke siswa saat
        // pertanyaan, ke guru saat menjawab sampai selesai, lalu
        // balik ke awal sendiri.
        assert_eq!(guru_stage_phase("", false), "idle");
        assert_eq!(guru_stage_phase("Kenapa?", false), "question");
        assert_eq!(guru_stage_phase("Karena.", true), "answer");
        assert_eq!(guru_stage_phase("", true), "idle");
        let page = stage_page_html("guru-siswa");
        let bridge = &page[GURU_SISWA_HTML.rfind("</body>").unwrap()..];
        assert!(bridge.contains("__adiPhase==='question'"));
        assert!(bridge.contains("__adiPhase==='answer'"));
        assert!(bridge.contains("pose(mSiswa"));
        assert!(bridge.contains("pose(mulut,senyum,open)"));
        assert!(bridge.contains("pose(mulut,senyum,0)"));
        assert!(!bridge.contains("board.length*55"),
            "camera must not use a guessed question duration");
        assert!(!bridge.contains("ukuran()"));
        // 1.0.50: phase enforced per rendered frame + stale-eval
        // failsafe to idle, so the camera cannot stick on the
        // student after the card leaves.
        assert!(bridge.contains("__adiLastSet"));
        assert!(bridge.contains(">4000"));
        assert!(bridge.contains("window.__adiPhase='idle'"));
        assert!(bridge.contains("target=phase==='question'?-1:(phase==='answer'?1:0)"));
        assert!(bridge.contains("1-Math.exp(-dt/320)"));
        assert!(bridge.contains("window.__adiFokus=cur"));
        assert!(bridge.contains("adiEnforceCamera();"));
        assert!(bridge.contains("cam.position.set(x,3.2,15)"));
        // 1.0.53: bridge renders on eval (rAF can starve
        // headless, canvas froze on the student while the
        // bubble flipped to the answer), shared 24 fps cap,
        // context-lost reload guard.
        assert!(bridge.contains("window.__adiRenderNow=function(minGap)"));
        assert!(bridge.contains("window.__adiRenderNow(100)"));
        assert!(bridge.contains("r.render=function(a,b){window.__adiRenderNow();}"));
        assert!(bridge.contains("webglcontextlost"));
    }

    #[test]
    fn guru_stage_active_through_card_and_traverse_back() {
        // 1.0.53 sequence: idle quiet, question active,
        // answer active even between sentences, traverse
        // back active ~2 s past hold, then quiet again.
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.persona = "guru".into();
        assert!(!hud.stage_active_at(t0));
        hud.board_begin_question(7, "Kenapa langit biru?", t0);
        assert!(hud.stage_active_at(t0));
        assert!(hud.board_set_answer(7, "Karena hamburan cahaya.", t0));
        assert!(hud.board_answer_started(7));
        assert!(hud.stage_active_at(t0 + Duration::from_secs(5)));
        assert!(hud.board_answer_finished(7, t0 + Duration::from_secs(9)));
        // Hold + traverse back to opening framing.
        assert!(hud.stage_active_at(t0 + Duration::from_secs(9) + BOARD_HOLD));
        assert!(hud.stage_active_at(
            t0 + Duration::from_secs(9) + BOARD_HOLD + Duration::from_millis(1500)
        ));
        assert!(!hud.stage_active_at(
            t0 + Duration::from_secs(9) + BOARD_HOLD + Duration::from_secs(3)
        ));
        // Non-guru persona: card state never forces cadence.
        let mut hud = HudState::default();
        hud.persona = "adi-ai".into();
        hud.board_begin_question(7, "Halo?", t0);
        assert!(!hud.stage_active_at(t0));
    }

    #[test]
    fn guru_camera_phase_question_student_answer_teacher_idle_opening() {
        // 1.0.50 sequence Adi asked to prove before release:
        // pertanyaan -> siswa, jawaban -> guru, selesai -> awal.
        let t0 = Instant::now();
        let mut hud = HudState::default();
        assert_eq!(hud.board_stage_phase_at(t0), "idle");
        hud.board_begin_question(7, "Kenapa langit biru?", t0);
        assert_eq!(hud.board_stage_phase_at(t0), "question");
        assert!(hud.board_set_answer(7, "Karena hamburan cahaya.", t0));
        // Answer known but question still being read: student.
        assert_eq!(hud.board_stage_phase_at(t0), "question");
        assert!(hud.board_question_finished(7, t0 + Duration::from_secs(3)));
        // Flip after the readable hold: teacher.
        assert_eq!(
            hud.board_stage_phase_at(t0 + Duration::from_secs(3) + BOARD_MIN_QUESTION),
            "answer"
        );
        assert!(hud.board_answer_started(7));
        assert_eq!(hud.board_stage_phase_at(t0 + Duration::from_secs(4)), "answer");
        assert!(hud.board_answer_finished(7, t0 + Duration::from_secs(9)));
        // Hold: still teacher; after hold: opening framing.
        assert_eq!(hud.board_stage_phase_at(t0 + Duration::from_secs(9)), "answer");
        assert_eq!(
            hud.board_stage_phase_at(t0 + Duration::from_secs(9) + BOARD_HOLD),
            "idle"
        );
        // Lost answer: question done, no answer text -> stale
        // clear to idle, and late events cannot resurrect it.
        let mut hud = HudState::default();
        hud.board_begin_question(8, "Soal tanpa jawaban?", t0);
        assert!(hud.board_question_finished(8, t0 + Duration::from_secs(2)));
        assert!(!hud.board_expire_stale(t0 + Duration::from_secs(10)));
        assert_eq!(hud.board_stage_phase_at(t0 + Duration::from_secs(10)), "question");
        assert!(hud.board_expire_stale(t0 + BOARD_QUESTION_STALE + Duration::from_secs(1)));
        assert_eq!(
            hud.board_stage_phase_at(t0 + BOARD_QUESTION_STALE + Duration::from_secs(1)),
            "idle"
        );
        assert!(!hud.board_answer_started(8));
        assert!(!hud.board_set_answer(8, "Telat.", t0 + Duration::from_secs(60)));
        assert_eq!(hud.board_stage_phase_at(t0 + Duration::from_secs(60)), "idle");
    }

    #[test]
    fn guru_card_waits_for_real_speech_end() {
        // 1.0.45 (Adi): soal jangan hilang sebelum selesai
        // dibacakan; selesai baca baru pindah jawaban; jawaban
        // jangan hilang sebelum selesai + tahan sebentar.
        let t0 = Instant::now();
        let q = "Kenapa langit berwarna biru?";
        let a = "Karena cahaya matahari dihamburkan udara. Warna biru paling kuat dihamburkan, jadi langit terlihat biru.";
        let mut hud = HudState::default();
        hud.board_begin_question(7, q, t0);
        assert_eq!(hud.board_display_at(t0), q);
        // Answer known while the question is still being read:
        // card must NOT flip yet, however long reading takes.
        assert!(hud.board_set_answer(7, a, t0 + Duration::from_secs(1)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(30)), q,
            "question card flipped before its audio finished");
        // Question audio really finishes at +30 s: flip now.
        assert!(hud.board_question_finished(7, t0 + Duration::from_secs(30)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(30)), a);
        // Long answer still speaking at +90 s: still up.
        assert!(hud.board_answer_started(7));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(90)), a,
            "answer card vanished mid-speech");
        // Answer audio finishes: brief hold, then default card.
        assert!(hud.board_answer_finished(7, t0 + Duration::from_secs(95)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(96)), a);
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(95) + BOARD_HOLD), "");
    }

    #[test]
    fn guru_card_short_question_keeps_minimum_read_hold() {
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.board_begin_question(3, "Berapa 2 tambah 2?", t0);
        assert!(hud.board_set_answer(3, "Empat.", t0));
        // Audio done after 1 s, but the card stays readable 2.5 s
        // while the answer has not started sounding yet.
        assert!(hud.board_question_finished(3, t0 + Duration::from_secs(1)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(2)), "Berapa 2 tambah 2?");
        assert_eq!(hud.board_display_at(t0 + BOARD_MIN_QUESTION), "Empat.");
        // If the answer audio starts sooner, speech wins the flip.
        let mut hud2 = HudState::default();
        hud2.board_begin_question(4, "Berapa 2 tambah 2?", t0);
        assert!(hud2.board_set_answer(4, "Empat.", t0));
        assert!(hud2.board_question_finished(4, t0 + Duration::from_secs(1)));
        assert!(hud2.board_answer_started(4));
        assert_eq!(hud2.board_display_at(t0 + Duration::from_secs(1)), "Empat.");
    }

    #[test]
    fn guru_card_old_generation_cannot_hide_new_card() {
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.board_begin_question(1, "Soal lama?", t0);
        assert!(hud.board_set_answer(1, "Jawaban lama.", t0));
        // A newer question takes the card.
        hud.board_begin_question(2, "Soal baru yang lebih panjang?", t0 + Duration::from_secs(5));
        // Stale events/timers from generation 1 are no-ops.
        assert!(!hud.board_question_finished(1, t0 + Duration::from_secs(6)));
        assert!(!hud.board_answer_started(1));
        assert!(!hud.board_answer_finished(1, t0 + Duration::from_secs(6)));
        assert!(!hud.board_answer_failed(1, t0 + Duration::from_secs(6)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(60)),
            "Soal baru yang lebih panjang?");
        // Chatter clears under a fresh generation; late answer
        // events from the question cannot resurrect the card.
        hud.board_clear(3);
        assert!(!hud.board_answer_finished(2, t0 + Duration::from_secs(61)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(61)), "");
    }

    #[test]
    fn guru_card_tts_failure_keeps_card_readable() {
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.board_begin_question(9, "Kenapa bulan berubah bentuk?", t0);
        // Question TTS fails for good: question stays while the
        // answer is prepared, then flips to the answer.
        assert!(hud.board_question_failed(9, t0 + Duration::from_secs(2)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(20)),
            "Kenapa bulan berubah bentuk?");
        assert!(hud.board_set_answer(9, "Karena sudut cahaya matahari berubah.", t0 + Duration::from_secs(20)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(20)),
            "Karena sudut cahaya matahari berubah.");
        // Answer TTS fails too: card stays readable, then leaves.
        assert!(hud.board_answer_failed(9, t0 + Duration::from_secs(21)));
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(24)),
            "Karena sudut cahaya matahari berubah.");
        assert_eq!(hud.board_display_at(t0 + Duration::from_secs(21) + BOARD_FAILED_HOLD), "");
    }

    #[test]
    fn subtitle_follows_sentence_over_measured_duration() {
        let text = "Halo Rina, selamat datang. Hari ini kita belajar pecahan. Siapa mau coba contoh pertama?";
        let chunks = subtitle_chunks(text);
        assert_eq!(chunks.len(), 3, "{chunks:?}");
        let dur = Duration::from_secs(12);
        assert_eq!(subtitle_chunk_at(text, Duration::ZERO, dur), chunks[0]);
        assert_eq!(subtitle_chunk_at(text, Duration::from_secs(6), dur), chunks[1]);
        assert_eq!(subtitle_chunk_at(text, Duration::from_secs(11), dur), chunks[2]);
        assert_eq!(subtitle_chunk_at(text, dur, dur), chunks[2]);
        // Hud-level: nothing before audio starts, sentence while
        // it sounds, last sentence through the brief hold, then off.
        let t0 = Instant::now();
        let mut hud = HudState::default();
        hud.subtitle_source = text.into();
        assert_eq!(hud.subtitle_at(t0), "", "subtitle before audio start");
        hud.subtitle_begin(42, text, t0, dur);
        assert_eq!(hud.subtitle_at(t0 + Duration::from_secs(1)), chunks[0]);
        assert_eq!(hud.subtitle_at(t0 + Duration::from_secs(6)), chunks[1]);
        // A stale finish from another utterance changes nothing.
        assert!(!hud.subtitle_finish(41, t0 + Duration::from_secs(6)));
        assert_eq!(hud.subtitle_at(t0 + Duration::from_secs(11)), chunks[2]);
        assert!(hud.subtitle_finish(42, t0 + dur));
        assert_eq!(hud.subtitle_at(t0 + dur + Duration::from_millis(300)), chunks[2]);
        assert_eq!(hud.subtitle_at(t0 + dur + SUBTITLE_HOLD), "");
        // Long single sentence splits into readable chunks.
        let long = "Pecahan adalah bagian dari satu benda utuh yang dibagi sama besar, misalnya satu kue dibagi empat potong yang sama, lalu kita ambil satu potongnya saja untuk dimakan bersama teman";
        let lc = subtitle_chunks(long);
        assert!(lc.len() >= 2 && lc.iter().all(|c| c.chars().count() <= 84), "{lc:?}");
    }

    #[test]
    fn speech_stays_fresh_no_same_opener_back_to_back() {
        // Ximena 03:15: everything fresh, no fixed sentence pattern.
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        let mut events: Vec<Event> = Vec::new();
        for n in ["Rina","Budi","Sari","Dewi","Agus","Putri","Rudi","Maya"] {
            events.push(ev(n, "", Priority::NewViewer));
            events.push(Event { gift_name: "follow".into(), ..ev(n, "", Priority::Social) });
            events.push(ev(n, "halo bang", Priority::Comment));
            events.push(Event { gift_name: "Rose".into(), ..ev(n, "", Priority::Gift) });
            events.push(ev(n, "makasih ya", Priority::Comment));
            events.push(ev(n, "lagi main apa?", Priority::Comment));
        }
        let opener = |line: &str, who: &str| skeleton(line, who, "Rose")
            .split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        let mut prev_opener = String::new();
        let mut uniq = std::collections::HashSet::new();
        for e in &events {
            let r = b.reply(e).unwrap();
            let op = opener(&r, &safe_name(&e.user));
            assert_ne!(op, prev_opener, "same opener back-to-back: {r}");
            prev_opener = op;
            uniq.insert(skeleton(&r, &safe_name(&e.user), "Rose"));
            b.remember(e, &r);
        }
        assert!(uniq.len() >= 30, "too repetitive: {} unique of {}", uniq.len(), events.len());
        // Preread intros vary too.
        let mut prev = String::new();
        for n in ["Ani","Bambang","Citra","Dedi"] {
            let phrase = b.preread_phrase(&ev(n, "halo", Priority::Comment));
            assert_ne!(skeleton(&phrase, n, ""), prev);
            prev = skeleton(&phrase, n, "");
        }
        // Gemini prompt: anti-repeat now covers comments as well.
        let p = b.gemini_prompt(&ev("Rina", "halo", Priority::Comment));
        assert!(p.contains("JANGAN ulangi") && p.contains("fresh"), "{p}");
        assert!(p.contains("waktu Asia/Jakarta"), "{p}");
    }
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
        // All limited: error surfaces, but at most GEMINI_MAX_KEYS
        // keys per utterance (1.0.41), never the whole list.
        let mut tried = 0;
        let err = try_keys_rotating(&keys, 0, |_| { tried += 1; Err("HTTP 429 x".into()) }).unwrap_err();
        assert_eq!(tried, GEMINI_MAX_KEYS);
        assert!(err.starts_with("HTTP 429"));
        // Empty list is a clean error, not a panic.
        assert!(try_keys_rotating(&[], 0, |_| Ok("x".into())).is_err());
        // Key list cleaning: trim, drop empties and duplicates.
        assert_eq!(clean_keys(vec![" a ".into(), "".into(), "a".into(), "b".into()]),
                   vec!["a".to_string(), "b".to_string()]);
    }
    #[test]
    fn gemini_attempts_bounded_models_keys_and_classes() {
        let keys: Vec<String> = (0..6).map(|i| format!("k{i}")).collect();
        let far = || Instant::now() + GEMINI_DEADLINE;
        // Quota everywhere: exactly 2 keys x 2 models, then stop.
        let mut calls: Vec<(String, String)> = Vec::new();
        let err = gemini_attempts(&keys, 0, far(), |k, m, budget| {
            assert!(budget <= GEMINI_ATTEMPT_TIMEOUT && budget > Duration::ZERO);
            calls.push((k.to_string(), m.to_string()));
            Err("HTTP 429 kuota".into())
        })
        .unwrap_err();
        assert!(err.starts_with("HTTP 429"));
        assert_eq!(calls.len(), GEMINI_MAX_KEYS * GEMINI_MAX_MODELS);
        assert_eq!(
            calls.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            vec!["k0", "k0", "k1", "k1"]
        );
        // Server outage: models only, keys are NOT rotated.
        let mut n = 0;
        let _ = gemini_attempts(&keys, 0, far(), |_, _, _| {
            n += 1;
            Err("HTTP 503 server Gemini gangguan".into())
        })
        .unwrap_err();
        assert_eq!(n, GEMINI_MAX_MODELS);
        // Bad key: straight to next key, same first model.
        let mut seen: Vec<(String, String)> = Vec::new();
        let (reply, used, model) = gemini_attempts(&keys, 0, far(), |k, m, _| {
            seen.push((k.to_string(), m.to_string()));
            if k == "k0" {
                Err("HTTP 403 key salah".into())
            } else {
                Ok("siap".into())
            }
        })
        .unwrap();
        assert_eq!((reply.as_str(), used), ("siap", 1));
        assert_eq!(model, GEMINI_MODELS[0]);
        assert_eq!(seen.len(), 2);
        // Empty + safety: non-retryable, exactly one attempt.
        for e in ["Gemini menjawab kosong", "Gemini memblokir jawaban (safety: SAFETY)"] {
            let mut n = 0;
            let _ = gemini_attempts(&keys, 0, far(), |_, _, _| {
                n += 1;
                Err(e.into())
            })
            .unwrap_err();
            assert_eq!(n, 1, "{e}");
        }
        // Empty Ok text is also non-retryable.
        let mut n = 0;
        let _ = gemini_attempts(&keys, 0, far(), |_, _, _| {
            n += 1;
            Ok("   ".into())
        })
        .unwrap_err();
        assert_eq!(n, 1);
    }
    #[test]
    fn gemini_network_fast_retry_once_then_breaker_class() {
        let keys: Vec<String> = (0..4).map(|i| format!("k{i}")).collect();
        // Fast network failure (stale pooled socket): one retry on
        // the SAME key+model, then stop. No key rotation.
        let mut calls: Vec<String> = Vec::new();
        let err = gemini_attempts(&keys, 0, Instant::now() + GEMINI_DEADLINE, |k, _, _| {
            calls.push(k.to_string());
            Err("Koneksi ke Google gagal, cek internet/firewall (x)".into())
        })
        .unwrap_err();
        assert_eq!(calls, vec!["k0".to_string(), "k0".to_string()]);
        assert_eq!(gemini_fail_class(&err), GeminiFail::Network);
        assert!(!key_exhausted(&err), "network must not rotate keys");
        // Slow network failure: no retry at all.
        let mut n = 0;
        let _ = gemini_attempts(&keys, 0, Instant::now() + GEMINI_DEADLINE, |_, _, _| {
            n += 1;
            std::thread::sleep(Duration::from_millis(2_100));
            Err("Koneksi ke Google timeout (x)".into())
        })
        .unwrap_err();
        assert_eq!(n, 1);
    }
    #[test]
    fn gemini_deadline_stops_attempts() {
        let keys: Vec<String> = (0..4).map(|i| format!("k{i}")).collect();
        // Each attempt burns 80 ms of a 150 ms deadline: the
        // engine must stop instead of starting attempt after
        // attempt (quota errors would otherwise allow 4).
        let started = Instant::now();
        let mut n = 0;
        let _ = gemini_attempts(&keys, 0, started + Duration::from_millis(150), |_, _, budget| {
            n += 1;
            assert!(budget <= Duration::from_millis(150));
            std::thread::sleep(Duration::from_millis(80));
            Err("HTTP 429 kuota".into())
        })
        .unwrap_err();
        assert!(n <= 2, "attempts past deadline: {n}");
        assert!(started.elapsed() < Duration::from_millis(400));
        // Already-expired deadline: zero attempts.
        let mut n = 0;
        let _ = gemini_attempts(&keys, 0, Instant::now() - Duration::from_secs(1), |_, _, _| {
            n += 1;
            Ok("x".into())
        })
        .unwrap_err();
        assert_eq!(n, 0);
        assert_eq!(GEMINI_DEADLINE, Duration::from_secs(12));
    }
    #[test]
    fn gemini_generation_and_gift_goal_helpers() {
        let g1 = gemini_generation_next();
        assert!(gemini_generation_is_current(g1));
        let g2 = gemini_generation_next();
        assert!(!gemini_generation_is_current(g1), "stale reply must drop");
        assert!(gemini_generation_is_current(g2));
        gemini_generation_invalidate();
        assert!(!gemini_generation_is_current(g2));
        assert!(!gemini_generation_is_current(0));
        // Unknown gift value never invents coins.
        assert_eq!(gift_goal_coins(0, 5), 0);
        assert_eq!(gift_goal_coins(1, 5), 5);
        assert_eq!(gift_goal_coins(100, 3), 300);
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
        // No idle talk: quiet LIVE = silence, only opening speaks.
        assert!(b.reply(&ev("", "", Priority::Idle)).is_none());
        assert!(b.reply(&ev("", "__opening__", Priority::Idle)).is_some());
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
    fn queue_flood_keeps_freshest_and_bounds_pileup() {
        // Flood while one utterance is speaking. 1.0.39 kept 12
        // queued utterances: oldest gifts g0-g5 and questions
        // q0-q3, dropped the newest question q4 and gift g9, and
        // the join greeting named user0-user3 however late it
        // finally spoke. Now the queue is a fresh sliding window.
        let mut q = Queue::new();
        for i in 0..60 {
            q.push(Event::new(&format!("user{i}"), "", Priority::NewViewer), "");
        }
        for i in 0..40 {
            let mut e = Event::new(&format!("liker{i}"), "", Priority::Social);
            e.gift_name = "like".into();
            q.push(e, "");
        }
        for i in 0..20 {
            q.push(ev(&format!("c{i}"), &format!("komentar nomor {i} halo"), Priority::Comment), "");
        }
        for i in 0..5 {
            q.push(ev(&format!("q{i}"), &format!("pertanyaan nomor {i}?"), Priority::Comment), "");
        }
        for i in 0..10 {
            let mut e = Event::new(&format!("g{i}"), "", Priority::Gift);
            e.gift_name = "Rose".into();
            e.gift_coins = i + 1;
            q.push(e, "");
        }
        // 5 gifts + 3 questions + 1 like-thanks + 1 join greeting.
        assert_eq!(q.len(), 10);
        assert_eq!(q.merged, 58 + 39, "burst joins/likes aggregate, not queue");
        assert_eq!(q.dropped, 22 + 5, "stale comments + smallest gifts evicted");
        let order: Vec<String> = std::iter::from_fn(|| q.pop())
            .map(|e| format!("{}:{}", e.user, e.gift_coins))
            .collect();
        assert_eq!(
            order,
            vec![
                "g5:6", "g6:7", "g7:8", "g8:9", "g9:10", // biggest gifts kept
                "q2:0", "q3:0", "q4:0",                   // freshest questions
                "liker36, liker37, liker38, liker39:0",    // latest likers named
                "user56, user57, user58, user59:0",        // latest joiners named
            ]
        );
    }
    #[test]
    fn queue_stale_events_expire_instead_of_speaking_late() {
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        // Chatter expires at 35 s, greeting at 45 s, question and
        // gift survive; pop skips the stale head in the same call.
        let mut q = Queue::new();
        q.push_at(ev("joiner", "", Priority::NewViewer), "", t0);
        q.push_at(ev("Rina", "halo bang", Priority::Comment), "", t0);
        q.push_at(ev("Budi", "kenapa langit biru", Priority::Comment), "", t0);
        let mut g = ev("Sari", "", Priority::Gift);
        g.gift_name = "Rose".into();
        q.push_at(g, "", t0);
        assert_eq!(q.len_at(at(36)), 3, "chatter already stale");
        assert_eq!(q.peek_at(at(36)), Some(Priority::Gift));
        assert_eq!(q.pop_at(at(36)).unwrap().user, "Sari");
        // Question-word comment without "?" is a question: still
        // fresh at 60 s, gone after 90 s.
        assert_eq!(q.pop_at(at(60)).unwrap().user, "Budi");
        assert!(q.pop_at(at(46)).is_none(), "join greeting expired at 45 s");
        assert_eq!(q.dropped, 2);
        let mut q = Queue::new();
        q.push_at(ev("Budi", "pecahan itu apa?", Priority::Comment), "", t0);
        assert!(q.pop_at(at(91)).is_none(), "question expires after 90 s");
        // Gift thanks survive longest, but not forever.
        let mut q = Queue::new();
        let mut g = ev("Sari", "", Priority::Gift);
        g.gift_name = "Rose".into();
        q.push_at(g, "", t0);
        assert!(q.pop_at(at(239)).is_some());
        // Manual test + opening never expire.
        let mut q = Queue::new();
        q.push_manual(ev("Rina", "halo bang", Priority::Comment), "").unwrap();
        q.push_at(ev("", "__opening__", Priority::Idle), "", t0);
        assert_eq!(q.pop_at(at(3600)).unwrap().user, "Rina");
        assert_eq!(q.pop_at(at(3600)).unwrap().text, "__opening__");
    }
    #[test]
    fn queue_gift_priority_merge_and_big_gift_jump() {
        let t0 = Instant::now();
        // Gift never waits behind queued comments.
        let mut q = Queue::new();
        q.push(ev("a", "halo semua", Priority::Comment), "");
        q.push(ev("b", "pertanyaan penting?", Priority::Comment), "");
        let mut g = ev("c", "", Priority::Gift);
        g.gift_name = "Rose".into();
        q.push(g, "");
        assert_eq!(q.pop().unwrap().user, "c");
        // Big gift jumps five small queued gifts and evicts the
        // smallest instead of being dropped at the cap.
        let mut q = Queue::new();
        for i in 1..=5u64 {
            let mut g = ev(&format!("g{i}"), "", Priority::Gift);
            g.gift_name = "Rose".into();
            g.gift_coins = i;
            assert!(q.push(g, ""));
        }
        let mut big = ev("sultan", "", Priority::Gift);
        big.gift_name = "Galaxy".into();
        big.gift_coins = 1000;
        assert!(q.push(big, ""));
        assert_eq!(q.len(), 5);
        assert_eq!(q.pop().unwrap().user, "sultan");
        let rest: Vec<u64> = std::iter::from_fn(|| q.pop()).map(|e| e.gift_coins).collect();
        assert_eq!(rest, vec![2, 3, 4, 5], "smallest gift evicted, FIFO kept");
        // Equal small gift at a full cap is dropped, first-come kept.
        let mut q = Queue::new();
        for i in 0..5 {
            let mut g = ev(&format!("g{i}"), "", Priority::Gift);
            g.gift_name = "Rose".into();
            g.gift_coins = 1;
            assert!(q.push(g, ""));
        }
        let mut late = ev("late", "", Priority::Gift);
        late.gift_name = "Rose".into();
        late.gift_coins = 1;
        assert!(!q.push(late, ""), "cap victim reports not-accepted");
        // Repeat gift from one viewer: websocket/DOM copy inside
        // 6 s dedupes; a legit repeat after that merges into one
        // thanks for the total instead of a second utterance.
        let rose = |coins| {
            let mut g = ev("Rina", "sent Rose", Priority::Gift);
            g.gift_name = "Rose".into();
            g.gift_coins = coins;
            g
        };
        let mut q = Queue::new();
        assert!(q.push_at(rose(1), "", t0));
        assert!(!q.push_at(rose(1), "", t0 + Duration::from_secs(2)), "DOM copy");
        assert!(q.push_at(rose(1), "", t0 + Duration::from_secs(7)), "legit repeat");
        assert_eq!(q.len(), 1);
        assert_eq!(q.merged, 1);
        assert_eq!(q.pop().unwrap().gift_coins, 2);
    }
    #[test]
    fn queue_same_viewer_supersede_keeps_question() {
        // Correction/follow-up replaces the queued older comment:
        // answered once, with the fresh text.
        let mut q = Queue::new();
        q.push(ev("Rina", "halo kak", Priority::Comment), "");
        q.push(ev("Rina", "pecahan itu apa?", Priority::Comment), "");
        q.push(ev("Budi", "halo juga", Priority::Comment), "");
        assert_eq!(q.len(), 2, "Rina once + Budi, no pileup per viewer");
        assert_eq!(q.pop().unwrap().text, "pecahan itu apa?");
        // Later chatter from the same viewer does not kill their
        // queued question (Pak Guru Q&A stays answerable).
        let mut q = Queue::new();
        q.push(ev("Rina", "pecahan itu apa?", Priority::Comment), "");
        q.push(ev("Rina", "halo kak", Priority::Comment), "");
        assert_eq!(q.len(), 2);
        assert_eq!(q.pop().unwrap().text, "pecahan itu apa?");
        // Dedupe matches across paths despite @/case/spacing.
        let mut q = Queue::new();
        assert!(q.push(ev("@Rina", "halo  bang", Priority::Comment), ""));
        assert!(!q.push(ev("rina", "halo bang", Priority::Comment), ""));
        // Clear starts a new session: opening + same comment again.
        q.clear();
        assert!(q.push(ev("", "__opening__", Priority::Idle), ""));
        assert!(q.push(ev("rina", "halo bang", Priority::Comment), ""));
    }
    #[test]
    fn aggregated_greeting_names_people_and_stays_out_of_threads() {
        assert_eq!(safe_name("Rina, Budi"), "Rina, Budi");
        assert_eq!(safe_name("anjing123, Budi"), "kak, Budi");
        let mut b = Brain::new(Persona::AdiAi, "Adi AI", "", "");
        b.remember(&ev("Rina, Budi", "", Priority::NewViewer), "Halo Rina, Budi!");
        assert!(b.is_returning("Rina") && b.is_returning("Budi"));
        // Group greeting must not become Rina's discussion thread.
        let p = b.gemini_prompt(&ev("Rina", "halo kak", Priority::Comment));
        assert!(!p.contains("Pembahasan sebelumnya"), "{p}");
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
        let (events, stage) = parse_dom_payload_for(payload, "syauqiarjiu");
        assert_eq!(events.len(), 3, "{stage}");
        assert_eq!(events[0].priority, Priority::Comment);
        assert_eq!(events[1].priority, Priority::Gift);
        assert_eq!(events[2].priority, Priority::NewViewer);
        assert!(stage.contains("terhubung"), "{stage}");
        let (_, stage2) = parse_dom_payload_for(
            r#"{"url":"https://www.tiktok.com/@x","nodes":0,"items":[]}"#,
            "syauqiarjiu",
        );
        assert!(stage2.contains("bukan room"), "{stage2}");
        // 1.0.46: another room's LIVE page yields NO events, even
        // with chat items present (redirect before our LIVE shows).
        let foreign = r#"{"url":"https://www.tiktok.com/@pcdiyofficial2/live","nodes":9,"items":[
          {"user":"pcdiyofficial2","text":"PCDIY CURATED OFFICE STORE2 146"}]}"#;
        let (events, stage) = parse_dom_payload_for(foreign, "syauqiarjiu");
        assert!(events.is_empty(), "{stage}");
        assert!(stage.contains("room lain diabaikan"), "{stage}");
        assert!(is_own_live_url(
            "https://www.tiktok.com/@SyauqiArjiu/live?lang=id",
            "@syauqiarjiu"
        ));
        assert!(!is_own_live_url(
            "https://www.tiktok.com/@syauqiarjiu",
            "syauqiarjiu"
        ));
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
        assert!(!p.contains("Pembahasan sebelumnya"), "no history yet: {p}");
        // History is bounded to CONTEXT_TURNS and truncated.
        for i in 0..20 {
            b.remember(&ev(&format!("user{i}"), &"x".repeat(300), Priority::Comment),
                       &"y".repeat(300));
        }
        assert_eq!(b.history_len(), CONTEXT_TURNS);
        // Per-viewer: Rina has no thread yet, other viewers' turns
        // must not leak into her prompt (09:15).
        let p = b.gemini_prompt(&comment_ev);
        assert!(!p.contains("Pembahasan sebelumnya"), "{p}");
        assert!(!p.contains("user19"), "no cross-viewer leak: {p}");
        assert!(p.chars().count() < 3200, "prompt bounded: {}", p.chars().count());
        // Same viewer follow-up continues her own discussion.
        b.remember(&ev("Rina", "kak pecahan itu apa?", Priority::Comment),
                   "Pecahan itu bagian dari satu utuh, Rina.");
        b.remember(&ev("Budi", "kak fotosintesis apa?", Priority::Comment),
                   "Itu tumbuhan bikin makanan sendiri, Budi.");
        let p = b.gemini_prompt(&ev("Rina", "contohnya dong kak", Priority::Comment));
        assert!(p.contains("Pembahasan sebelumnya dengan Rina"), "{p}");
        assert!(p.contains("pecahan"), "{p}");
        let ctx = p.split("Sapaan/kalimat terakhir").next().unwrap();
        assert!(!ctx.contains("fotosintesis"), "Budi thread must not leak: {p}");
        let p = b.gemini_prompt(&ev("Budi", "terus oksigennya dari mana?", Priority::Comment));
        // Context section is Budi-only (anti-repeat skeletons of
        // spoken lines may still list other phrases, by design).
        let ctx = p.split("Sapaan/kalimat terakhir").next().unwrap();
        assert!(ctx.contains("kak fotosintesis apa") && !ctx.contains("pecahan"), "{p}");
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

/// True only when `url` is exactly our own LIVE page
/// (tiktok.com/@<own>/live). 1.0.46: when our LIVE has not
/// appeared yet TikTok redirects /@own/live to a recommended
/// LIVE of someone else; reading that page fed another room's
/// comments to Pak Guru non-stop.
pub fn is_own_live_url(url: &str, own_username: &str) -> bool {
    let own = own_username.trim().trim_start_matches('@');
    if own.is_empty() {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(pos) = lower.find("/@") else {
        return false;
    };
    let rest = &lower[pos + 2..];
    let mut parts = rest.split('/');
    let user = parts.next().unwrap_or("");
    let page = parts.next().unwrap_or("");
    let page = page.split(['?', '#']).next().unwrap_or("");
    user.eq_ignore_ascii_case(own) && page == "live"
}

/// Parse DOM_JS payload into events + diagnostic stage string.
/// Events are returned ONLY from our own LIVE page.
pub fn parse_dom_payload_for(payload: &str, own_username: &str) -> (Vec<Event>, String) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return (Vec::new(), "payload DOM tidak terbaca".into());
    };
    let url = v["url"].as_str().unwrap_or("");
    let nodes = v["nodes"].as_u64().unwrap_or(0);
    if !is_own_live_url(url, own_username) {
        return (
            Vec::new(),
            format!(
                "menunggu LIVE sendiri muncul (halaman sekarang bukan room @{}) - komentar room lain diabaikan",
                own_username.trim().trim_start_matches('@')
            ),
        );
    }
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
            events.push(Event { avatar_url: item["avatar"].as_str().unwrap_or("").trim().to_string(), ..Event { user, text, priority, gift_name, avatar_url: String::new(), gift_coins: 0, preread: false, board_gen: 0 } });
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
        a[i]=128+Math.round(v*lv*112);
      }
    }};
  }catch(e){}
  window.__adiSet=function(level,hex,gift){
    window.__adiLevel=Math.max(level,(window.__adiLevel||0)*0.72); if(level<0.02)window.__adiLevel=level;
    if(hex&&hex!==window.__adiColor){window.__adiColor=hex; try{warnai(hex);}catch(e){}}
    if(gift&&!window.__adiGift){try{aksi='senang'; mulai=performance.now();}catch(e){}} window.__adiGift=!!gift;
  };
})();
</script>
"#;

/// Ximena's own Pak Guru AI page (`pak-guru-ai.html`, sent
/// 2026-12-27): NOT just a head — a complete classroom scene
/// (gaming chair, desk, laptop, plants, question card) with
/// its own reaction poses. Embedded byte-identical and used as
/// the WHOLE stage for the Guru persona, exactly as her file:
/// no Micin accessories (gift menu/HUD rings/collar/title) are
/// drawn over it. The chalkboard shows the question, then the
/// short answer; her control panel is hidden from the stream;
/// the mouth chatters from the real TTS level through her own
/// analyser path. Offline three.js (MIT, in-file license).
pub const GURU_HTML: &str = include_str!("../assets/pak-guru-ai.html");

/// Adi's newer Pak Guru AI page (`pak-guru-ai__8.html`, sent
/// 2026-12-29): same teacher plus a student beside him who
/// mouths the question, answer-styled card (`jawab` class),
/// viewer photo in the reaction toast. Added as a selectable
/// visual option (1.0.47) WITHOUT removing the previous scene;
/// embedded byte-identical exactly as his file.
pub const GURU_SISWA_HTML: &str =
    include_str!("../assets/pak-guru-ai-siswa.html");

/// Minimal bridge appended to her Guru scene at runtime (her file
/// on disk stays byte-identical). Hides `#panel` (board text /
/// viewer name / sentence inputs + reaction buttons) from the
/// stream and exposes `window.__adiSet(level, board, viewer,
/// reaction, seq)`: real TTS level drives her `analis` mouth
/// path, `board` is written to her chalkboard via her own
/// `tulis()`, `viewer` fills her name field, and a new `seq`
/// fires her own `mulaiAksi(reaction)` pose/emoji burst once.
pub const GURU_BRIDGE_JS: &str = r#"
<script>
(function(){
  var st=document.createElement('style');
  st.textContent='#panel{display:none!important}';
  document.documentElement.appendChild(st);
  // 1.0.46: no bottom subtitle strip -- redundant with the
  // top question/answer card, which is the only text shown.
  var p=document.getElementById('panel'); if(p)p.hidden=true;
  window.__adiLevel=0; window.__adiBoard=''; window.__adiSeq=-1; window.__adiPhase='idle'; window.__adiSpeaking=false; window.__adiLastSet=performance.now(); window.__adiFokusAt=performance.now(); window.__adiFokus=0;
  // 1.0.51 camera phase, real-path fix: Adi's laptop still
  // showed the student during the answer card. The 1.0.50
  // bridge only nudged the page's own `fokus` on rendered
  // frames with a per-frame factor capped at dt=100 ms, so
  // at the low/variable stage fps on a Ryzen 3 the traverse
  // student -> teacher took longer than the answer itself
  // (reproduced in a real headless browser: fokus only -0.82
  // after 3 s of question, +0.86 after 4 s of answer). Now
  // the bridge owns the focus value, moves it by real elapsed
  // time (tau 320 ms, so ~1 s to cross either way at ANY
  // frame rate), enforces it on every AdiStudio eval as well
  // as every rendered frame, and overwrites the page's fokus
  // so the page loop can never fight it back.
  function adiEnforceCamera(){
    try{
      var nowMs=performance.now();
      if(nowMs-(window.__adiLastSet||0)>4000){
        window.__adiPhase='idle'; window.__adiSpeaking=false;
        window.__adiLevel=0;
      }
      var phase=window.__adiPhase||'idle';
      if(typeof siswaBicara!=='undefined')
        siswaBicara=phase==='question'?nowMs+2500:0;
      if(typeof guruSampai!=='undefined')
        guruSampai=phase==='answer'?nowMs+2500:0;
      if(typeof tampil!=='undefined')tampil=phase!=='idle';
      if(typeof kalimat!=='undefined'&&phase!=='answer')
        kalimat='';
      var target=phase==='question'?-1:(phase==='answer'?1:0);
      var dt=Math.min(1000,Math.max(0,nowMs-(window.__adiFokusAt||nowMs)));
      window.__adiFokusAt=nowMs;
      var cur=(typeof window.__adiFokus==='number')?window.__adiFokus:0;
      cur+=(target-cur)*(1-Math.exp(-dt/320));
      if(Math.abs(target-cur)<0.01)cur=target;
      window.__adiFokus=cur;
      if(typeof fokus!=='undefined')fokus=cur;
      // Student scene only: the klasik page has one teacher
      // and its own framing (cam y 3.9, zoom base 1.35); the
      // bridge must not pan it to an empty student side.
      if(typeof siswaBicara!=='undefined'&&typeof cam!=='undefined'&&cam){
        var f=Math.abs(cur), x=cur*1.03;
        cam.zoom=1.2+f*0.45;
        cam.position.set(x,3.2,15);
        cam.lookAt(x,2.75+f*0.15,0);
        cam.updateProjectionMatrix();
      }
    }catch(e){}
  }
  // Ryzen 3 / Vega performance (1.0.43), visual unchanged: her
  // page renders at display vsync (60) while AdiStudio captures
  // the stage at 24 fps, so cap real WebGL renders to 24 fps;
  // cap pixel ratio at 1 (stage is captured 540x960 anyway);
  // shadow map 2048 -> 1024 refreshed at 10 fps (shadows stay,
  // they just update slower than the teacher); static scenery
  // stops recomputing matrices every frame. If measured fps
  // still sags, pixel ratio steps down and back up by itself.
  try{
    // 1.0.44: never call her ukuran function from the bridge. It
    // resets cam.position/lookAt to the page-load framing, while
    // her animation loop frames the shot differently every frame;
    // a bridge ukuran call right before a render produced one
    // shifted frame = the visible downward "detak" every ~2 s
    // (measured in Adi's viewer video: jump every 2.04 s).
    // setPixelRatio reapplies the renderer size by itself.
    r.setPixelRatio(Math.min(window.devicePixelRatio||1,1));
    if(typeof L!=='undefined'&&L.shadow){
      L.shadow.mapSize.set(1024,1024);
      if(L.shadow.map){L.shadow.map.dispose(); L.shadow.map=null;}
    }
    r.shadowMap.autoUpdate=false; r.shadowMap.needsUpdate=true;
    setInterval(function(){r.shadowMap.needsUpdate=true;},100);
    var animated=new Set();
    [typeof guru!=='undefined'?guru:null,
     typeof siswa!=='undefined'?siswa:null,
     typeof kepala!=='undefined'?kepala:null,
     typeof mulut!=='undefined'?mulut:null,
     typeof senyum!=='undefined'?senyum:null]
      .forEach(function(o){if(o)o.traverse(function(c){animated.add(c);});});
    if(typeof tangan!=='undefined')tangan.forEach(function(o){
      o.traverse(function(c){animated.add(c);});});
    if(typeof mata!=='undefined')mata.forEach(function(o){
      o.traverse(function(c){animated.add(c);});});
    if(typeof alis!=='undefined')alis.forEach(function(o){animated.add(o);});
    scene.traverse(function(o){
      if(!animated.has(o)&&o!==scene){o.updateMatrix(); o.matrixAutoUpdate=false;}
    });
    var origRender=r.render.bind(r);
    var frames=0, fpsAt=performance.now(), ratio=1;
    // 1.0.53 (Ximena: kamera stuck di siswa, bubble berubah
    // tapi shot tidak geser ke Pak Guru): in the headless
    // stage browser the page rAF loop can starve to ~1-2 fps
    // (measured via CDP screencast: frames only arrived on
    // DOM bubble changes, canvas frozen at the student
    // framing while fokus/cam already pointed at the
    // teacher). So the bridge renders the scene itself on
    // every AdiStudio eval (33-50 ms while the card is up),
    // sharing one 24 fps cap with the page loop: total
    // renders never exceed the capture rate, but a fresh
    // canvas frame with the current camera/mouth is
    // guaranteed even if rAF never fires.
    window.__adiLastRender=0;
    window.__adiRenderNow=function(minGap){
      var now=performance.now();
      if(now-(window.__adiLastRender||0)<(minGap||40)) return;
      window.__adiLastRender=now; frames++;
      if(now-fpsAt>=2000){
        var fps=frames*1000/(now-fpsAt); frames=0; fpsAt=now;
        var next=ratio;
        if(fps<20&&ratio>0.7){next=Math.max(0.7,ratio-0.15);}
        else if(fps>23&&ratio<1){next=Math.min(1,ratio+0.15);}
        if(next!==ratio){ratio=next; r.setPixelRatio(ratio);}
      }
      // 1.0.49 mouth + camera are driven from the real speech
      // state on every rendered frame, after Adi's own animation
      // loop has run, so the frame that reaches the stream is the
      // one with the right mouth open: student while the question
      // is read, teacher while the answer (or any other line) is
      // spoken, both closed when the voice stops. His page files
      // stay byte-identical; this only poses their mouth objects.
      try{
        var lv=Math.max(0,Math.min(1,window.__adiLevel||0));
        var open=window.__adiSpeaking?(lv>0.02?Math.min(1,0.35+lv*1.15):0):0;
        var pose=function(mouth,smile,o){
          if(!mouth)return;
          mouth.visible=o>0.05;
          if(smile)smile.visible=!mouth.visible;
          mouth.scale.set(1-o*0.12,0.2+o*0.95,1);
        };
        var hasStudent=(typeof mSiswa!=='undefined'&&mSiswa);
        var reaction=(typeof aksi!=='undefined'&&aksi);
        if(window.__adiPhase==='question'&&hasStudent){
          pose(mSiswa,(typeof sSiswa!=='undefined'?sSiswa:null),open);
          if(!reaction)pose(mulut,senyum,0);
        }else{
          if(hasStudent)pose(mSiswa,(typeof sSiswa!=='undefined'?sSiswa:null),0);
          if(!reaction)pose(mulut,senyum,open);
        }
      }catch(e){}
      adiEnforceCamera();
      origRender(scene,cam);
    };
    r.render=function(a,b){window.__adiRenderNow();};
    // Frozen canvas with live DOM is also the WebGL
    // context-lost signature on the Vega iGPU: reload the
    // stage page once (her file + bridge, same framing
    // state re-sent by eval) instead of streaming a stuck
    // shot forever. window.name survives the reload and
    // rate-limits it to once per 30 s.
    try{
      r.domElement.addEventListener('webglcontextlost',function(e){
        e.preventDefault();
        var last=parseInt(window.name||'0',10)||0;
        if(Date.now()-last>30000){
          window.name=String(Date.now());
          setTimeout(function(){location.reload();},400);
        }
      });
    }catch(e){}
  }catch(e){}
  try{
    tahan=false; ngomong=false; kalimat='';
    sampel=new Uint8Array(512);
    analis={fftSize:512,getByteTimeDomainData:function(a){
      var lv=Math.max(0,Math.min(1,window.__adiLevel||0));
      var t=performance.now()/1000;
      for(var i=0;i<a.length;i++){
        var v=Math.sin(i*0.55+t*22)*0.7+Math.sin(i*0.23-t*31)*0.3;
        a[i]=128+Math.round(v*lv*112);
      }
    }};
  }catch(e){}
  window.__adiSet=function(level,board,viewer,reaction,seq,isAnswer,avatar,phase,speaking){
    window.__adiLevel=Math.max(level,(window.__adiLevel||0)*0.72); if(level<0.02)window.__adiLevel=level;
    window.__adiPhase=phase||'idle'; window.__adiSpeaking=!!speaking;
    window.__adiLastSet=performance.now();
    try{
      // 1.0.49 camera follows the card phase for as long as it
      // lasts (refreshed on every eval, never a guessed duration):
      // question -> student, answer -> teacher until it finishes,
      // idle -> back to the opening framing by itself.
      var until=performance.now()+2500;
      if(typeof siswaBicara!=='undefined')
        siswaBicara=window.__adiPhase==='question'?until:0;
      if(typeof guruSampai!=='undefined')
        guruSampai=window.__adiPhase==='answer'?until:0;
      if(typeof tampil!=='undefined')
        tampil=window.__adiPhase!=='idle';
      if(typeof kalimat!=='undefined')
        kalimat=window.__adiPhase==='answer'&&board?String(board).toLowerCase():'';
      adiEnforceCamera();
      // Question card only for material questions: board carries
      // the short material answer while it is spoken; every other
      // comment kind leaves her default card untouched.
      if(board!==undefined&&board!==window.__adiBoard){
        window.__adiBoard=board;
        var kn=document.getElementById('kn'), kq=document.getElementById('kq');
        var material=board&&board.indexOf('Silakan Bertanya')!==0;
        if(kn)kn.textContent=material?(isAnswer?'Pak Guru menjawab':(viewer?viewer+' bertanya':'')):'' ;
        // Siswa visual (his page): answer card gets her own
        // jawab styling, the student mouths the question while
        // it is read, kalimat drives his focus zoom to the
        // teacher while answering. No-ops on the klasik page,
        // which has none of these.
        var kartu=document.getElementById('kartu');
        if(kartu)kartu.classList.toggle('jawab',!!(material&&isAnswer));
        if(kq){
          var txt=material?board.replace(/\n/g,' '):'Tulis pertanyaanmu di komentar 👇';
          kq.textContent=txt;
          // Full text, never ellipsis: shrink the card font as
          // the question/answer grows so all of it fits.
          var n=txt.length;
          kq.style.fontSize=n<=42?'':(n<=80?'4.4cqw':(n<=140?'3.8cqw':(n<=220?'3.3cqw':'2.9cqw')));
          kq.style.lineHeight='1.28';
        }
      }
      if(viewer!==undefined){
        var n=document.getElementById('nama');
        if(n&&n.value!==viewer) n.value=viewer;
      }
      if(reaction&&seq!==window.__adiSeq){
        window.__adiSeq=seq;
        mulaiAksi(reaction,viewer,avatar);
      }
    }catch(e){}
    // Fresh canvas frame when the shot must move (see
    // __adiRenderNow): phase change or traverse still in
    // flight, throttled to ~10 fps so screencast readback
    // never blocks the eval thread; steady framing keeps
    // the page loop's own renders. Question -> student,
    // answer -> teacher, idle -> opening framing.
    try{
      var tgt=window.__adiPhase==='question'?-1:(window.__adiPhase==='answer'?1:0);
      if(window.__adiRenderNow&&(window.__adiPhase!==window.__adiLastPhase
          ||Math.abs(tgt-(window.__adiFokus||0))>0.02))
        window.__adiRenderNow(100);
      window.__adiLastPhase=window.__adiPhase;
    }catch(e){}
  };
})();
</script>
"#;

/// Her page + bridge, written to a temp file for the browser source.
fn page_with_bridge(page: &str, bridge: &str) -> String {
    let mut html = String::with_capacity(page.len() + bridge.len());
    if let Some(pos) = page.rfind("</body>") {
        html.push_str(&page[..pos]);
        html.push_str(bridge);
        html.push_str(&page[pos..]);
    } else {
        html.push_str(page);
        html.push_str(bridge);
    }
    html
}
pub fn head_page_html() -> String {
    page_with_bridge(HEAD_HTML, HEAD_BRIDGE_JS)
}
/// Stage page for a persona: Guru = her complete Pak Guru AI
/// classroom scene; every other persona = her Adi AI head page.
/// Never a substitute/fallback page.
pub fn stage_page_html(persona: &str) -> String {
    // "guru" = previous Pak Guru scene, "guru-siswa" = Adi's
    // newer scene with the student (1.0.47 visual option; the
    // previous scene stays selectable, never removed).
    if persona == "guru-siswa" {
        page_with_bridge(GURU_SISWA_HTML, GURU_BRIDGE_JS)
    } else if persona == "guru" {
        page_with_bridge(GURU_HTML, GURU_BRIDGE_JS)
    } else {
        head_page_html()
    }
}

/// Stage key carried in the AiCohost source media_path: persona
/// plus, for Guru, the chosen visual, so switching either
/// restarts the stage browser with the right page.
pub fn stage_key(persona: &str, guru_visual: &str) -> String {
    if persona == "guru" && guru_visual == "siswa" {
        "guru-siswa".into()
    } else {
        persona.to_string()
    }
}

/// Card text for the Guru scene: full question, then full
/// answer; idle restores her own default card text.
pub fn guru_board_text(text: &str) -> String {
    // 1.0.44: the card shows the question/answer in full; the
    // bridge auto-fits the font instead of truncating with an
    // ellipsis that cut answers mid-sentence.
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Camera/mouth phase for the Guru stage (1.0.49): the student
/// is framed and mouths the question while the question card is
/// up, the teacher while the answer card is up, and the opening
/// framing returns by itself once the card leaves.
pub fn guru_stage_phase(board: &str, is_answer: bool) -> &'static str {
    if board.trim().is_empty() {
        "idle"
    } else if is_answer {
        "answer"
    } else {
        "question"
    }
}

/// JS expression the browser thread evaluates ~10x/s to drive her
/// stage from AdiStudio state. Adi AI head: TTS level, panel
/// colour, gift burst. Guru scene: TTS level, chalkboard text
/// (question while it is read aloud, then the short answer),
/// viewer name, and her own reaction pose once per utterance.
pub fn head_live_eval() -> String {
    let hud = hud();
    if hud.persona == "guru" {
        // Card (1.0.45): full question while it is really being
        // read / thought about, flip to the full answer only
        // after the question audio finished, hold the answer
        // until its audio finished plus a brief hold. Subtitle
        // follows the sentence sounding now (measured duration).
        let now = Instant::now();
        let board = hud.board_display_at(now);
        let is_answer = hud.board_is_answer_at(now);
        // 1.0.49: camera/mouth phase follows the card for its
        // whole life, not a guessed timer.
        let phase = hud.board_stage_phase_at(now);
        return format!(
            "window.__adiSet&&window.__adiSet({:.3},{},{},{},{},{},{},{},{})",
            hud.level().clamp(0.0, 1.0),
            serde_json::to_string(&board).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(&hud.question_user).unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(&hud.reaction).unwrap_or_else(|_| "\"\"".into()),
            hud.speak_seq,
            is_answer,
            serde_json::to_string(&hud.question_avatar)
                .unwrap_or_else(|_| "\"\"".into()),
            serde_json::to_string(phase).unwrap_or_else(|_| "\"idle\"".into()),
            hud.speaking(),
        );
    }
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
