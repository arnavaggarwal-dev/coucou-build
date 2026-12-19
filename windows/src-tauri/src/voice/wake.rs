// « OK Coucou »: hearing the wake phrase in what Parakeet wrote, and telling
// speech from silence on the microphone. Nothing here touches the OS.

use crate::notes::builder::TimedWord;

/// Lower case, accents gone, everything but letters and digits a space.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let base = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ÿ' | 'ý' => 'y',
            'ñ' => 'n',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(base);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How Parakeet may write "OK".
fn is_ok(word: &str) -> bool {
    matches!(word, "ok" | "okay" | "oke" | "okey" | "hey")
}

/// How Parakeet may write "coucou", in one word. Said with a Brazilian
/// Portuguese accent it comes out as "cocku" (#813), with a Spanish accent as
/// "coco" (the Mac's spotter takes "coco" too); the others are the close spellings
/// of those accents. Not "cool": "okay, cool" is too common to wake on, nor
/// "gogo": "okay, go go" is something people say.
fn is_coucou(word: &str) -> bool {
    matches!(
        word,
        "coucou"
            | "coucous"
            | "cuckoo"
            | "cucu"
            | "kuku"
            | "koukou"
            | "cookoo"
            | "coocoo"
            | "cocou"
            | "kukuu"
            | "couscous"
            | "cocku"
            | "cocu"
            | "cuco"
            | "cuku"
            | "coku"
            | "kuko"
            | "coco"
            // Fork: how Parakeet wrote it for the user's voice.
            | "goo"
            | "googoo"
            | "gugu"
            | "gougou"
    )
}

/// …or in two.
fn is_coucou_pair(a: &str, b: &str) -> bool {
    matches!(
        (a, b),
        ("cou", "cou") | ("coo", "coo") | ("ku", "ku") | ("cu", "cu") | ("koo", "koo") | ("cuck", "oo") | ("co", "co") | ("goo", "goo")
    )
}

/// When `text` holds the wake phrase, what was said after it (maybe nothing).
/// The words keep their case and punctuation, as Parakeet wrote them.
/// Fork: the user's own wake name too (Notch → OK Coucou), said after "ok",
/// "okay" or "hey", or on its own at the very start: what follows it, as
/// `after_wake` gives it. A name of several words is matched word for word.
/// Without one, or when it isn't there, « OK Coucou » as before.
pub fn after_wake_named(text: &str, name: &str) -> Option<String> {
    let name = normalize(name);
    let name: Vec<&str> = name.split(' ').filter(|w| !w.is_empty()).collect();
    if !name.is_empty() {
        let words: Vec<&str> = text.split_whitespace().collect();
        let norm: Vec<String> = words.iter().map(|w| normalize(w)).collect();
        let named_at = |at: usize| norm.get(at..at + name.len()).is_some_and(|w| w.iter().map(String::as_str).eq(name.iter().copied()));
        let start = if named_at(0) {
            Some(name.len())
        } else {
            (0..norm.len()).find(|&i| is_ok(&norm[i]) && named_at(i + 1)).map(|i| i + 1 + name.len())
        };
        if let Some(start) = start {
            return Some(words[start..].join(" ").trim_start_matches([',', '.', '!', ' ']).trim().to_string());
        }
    }
    after_wake(text)
}

/// Fork: what follows the wake phrase the keyword spotter heard, in Parakeet's
/// transcript of the stretch of speech it was in (`words` timed from its
/// start). Parakeet's text after the wake phrase when it spells it in a way
/// `after_wake_named` knows; else the words that start once the phrase is
/// over, `spoken` seconds (how long the spotter heard it for) after the first.
pub fn after_spotted(text: &str, words: &[TimedWord], name: &str, spoken: f64) -> String {
    if let Some(rest) = after_wake_named(text, name) {
        return rest;
    }
    let Some(first) = words.first() else { return String::new() };
    let rest: Vec<&str> = words.iter().filter(|w| w.start >= first.start + spoken).map(|w| w.text.as_str()).collect();
    rest.join(" ").trim_start_matches([',', '.', '!', ' ']).trim().to_string()
}

pub fn after_wake(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let norm: Vec<String> = words.iter().map(|w| normalize(w)).collect();
    // "o.k." and "o k" become two tokens: glue them.
    let mut i = 0;
    while i < norm.len() {
        let mut ok_end = None;
        if is_ok(&norm[i]) {
            ok_end = Some(i + 1);
        } else if norm[i] == "o k" || (norm[i] == "o" && norm.get(i + 1).map(String::as_str) == Some("k")) {
            ok_end = Some(if norm[i] == "o" { i + 2 } else { i + 1 });
        }
        if let Some(j) = ok_end {
            // A word made of two ("ok coucou" written as one token is rare but happens).
            if let Some(w) = norm.get(j) {
                // Fork: the pair first, "goo goo" is one coucou, not "goo" and a question.
                if let Some(next) = norm.get(j + 1) {
                    if is_coucou_pair(w, next) {
                        return Some(words[j + 2..].join(" ").trim_start_matches([',', '.', '!', ' ']).trim().to_string());
                    }
                }
                let parts: Vec<&str> = w.split(' ').collect();
                if parts.len() == 1 && is_coucou(parts[0]) {
                    return Some(words[j + 1..].join(" ").trim_start_matches([',', '.', '!', ' ']).trim().to_string());
                }
            }
        }
        // "okcoucou" in one piece.
        if let Some(rest) = norm[i].strip_prefix("okay").or_else(|| norm[i].strip_prefix("ok")) {
            if is_coucou(rest.trim()) {
                return Some(words[i + 1..].join(" ").trim().to_string());
            }
        }
        i += 1;
    }
    None
}

/// Speech or silence, 30 ms at a time, against a noise floor that follows the
/// room. A stretch of speech is handed out once followed by `hangover` frames
/// of silence, or when it gets too long.
pub struct Vad {
    floor: f32,
    in_speech: bool,
    speech_frames: usize,
    silent_frames: usize,
    frame: Vec<f32>,
    /// The current stretch, with a little audio from before it began.
    current: Vec<f32>,
    preroll: std::collections::VecDeque<f32>,
    /// Silence that ends a stretch, in frames.
    pub hangover: usize,
}

pub const FRAME: usize = 480; // 30 ms at 16 kHz
const PREROLL: usize = 16_000 * 3 / 10;
const MAX_SEGMENT: usize = 16_000 * 12;

impl Default for Vad {
    fn default() -> Self {
        Self {
            floor: 0.004,
            in_speech: false,
            speech_frames: 0,
            silent_frames: 0,
            frame: Vec::with_capacity(FRAME),
            current: Vec::new(),
            preroll: std::collections::VecDeque::with_capacity(PREROLL),
            hangover: 25,
        }
    }
}

impl Vad {
    /// Fork: also read by the listening loop (a sentence begun in time counts).
    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    /// Feeds 16 kHz samples; the stretches of speech that ended.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        let mut done = Vec::new();
        for &s in samples {
            self.frame.push(s);
            if self.frame.len() < FRAME {
                continue;
            }
            let rms = (self.frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
            let speech = rms > (self.floor * 3.0).max(0.012);
            if !speech && !self.in_speech {
                self.floor = self.floor * 0.97 + rms * 0.03;
            }
            if self.in_speech {
                self.current.extend_from_slice(&self.frame);
                if speech {
                    self.silent_frames = 0;
                } else {
                    self.silent_frames += 1;
                }
                if self.silent_frames >= self.hangover || self.current.len() >= MAX_SEGMENT {
                    done.push(std::mem::take(&mut self.current));
                    self.in_speech = false;
                    self.speech_frames = 0;
                    self.silent_frames = 0;
                }
            } else if speech {
                self.speech_frames += 1;
                if self.speech_frames >= 3 {
                    self.in_speech = true;
                    self.current = self.preroll.drain(..).collect();
                    self.current.extend_from_slice(&self.frame);
                }
            } else {
                self.speech_frames = 0;
            }
            if !self.in_speech {
                for &x in &self.frame {
                    if self.preroll.len() == PREROLL {
                        self.preroll.pop_front();
                    }
                    self.preroll.push_back(x);
                }
            }
            self.frame.clear();
        }
        done
    }

    /// Forgets what is being heard (Coucou speaks, or dictation starts).
    pub fn reset(&mut self) {
        self.in_speech = false;
        self.speech_frames = 0;
        self.silent_frames = 0;
        self.current.clear();
        self.preroll.clear();
        self.frame.clear();
    }
}

/// "fr-FR" for a French answer, else None (the system's language).
pub fn speech_lang(text: &str) -> Option<&'static str> {
    let n = normalize(text);
    let words: Vec<&str> = n.split(' ').collect();
    let french = ["le", "la", "les", "est", "tu", "vous", "je", "un", "une", "des", "pour", "pas", "c", "et", "sur", "avec", "ton", "ta"];
    let count = words.iter().filter(|w| french.contains(w)).count();
    (count * 6 >= words.len().max(1) && count >= 1).then_some("fr-FR")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wake_phrase_however_parakeet_writes_it() {
        assert_eq!(after_wake("OK Coucou, play some music.").as_deref(), Some("play some music."));
        assert_eq!(after_wake("Okay, coucou! Quelle heure est-il ?").as_deref(), Some("Quelle heure est-il ?"));
        assert_eq!(after_wake("O.K. Cuckoo what's the weather").as_deref(), Some("what's the weather"));
        assert_eq!(after_wake("ok cou cou ajoute Stripe").as_deref(), Some("ajoute Stripe"));
        assert_eq!(after_wake("OK Coucou.").as_deref(), Some(""));
        assert_eq!(after_wake("Okay goo, what time is it").as_deref(), Some("what time is it"));
        assert_eq!(after_wake("ok goo goo play music").as_deref(), Some("play music"));
        assert_eq!(after_wake_named("Hey Sivraj, what time is it?", "Sivraj").as_deref(), Some("what time is it?"));
        assert_eq!(after_wake_named("Sivraj play some music", "sivraj").as_deref(), Some("play some music"));
        assert_eq!(after_wake_named("okay siv raj open spotify", "Siv Raj").as_deref(), Some("open spotify"));
        assert_eq!(after_wake_named("OK Coucou, the weather", "Sivraj").as_deref(), Some("the weather"));
        assert_eq!(after_wake_named("I told Sivraj about it", "Sivraj"), None);
        assert_eq!(after_wake_named("OK Coucou, the weather", "").as_deref(), Some("the weather"));
        assert_eq!(after_wake("Hey coucou, ça va ?").as_deref(), Some("ça va ?"));
        // A Brazilian speaker's « OK Coucou », as Parakeet wrote it (#813).
        assert_eq!(after_wake("Okay, cocku.").as_deref(), Some(""));
        assert_eq!(after_wake("Ok, cocku, que horas são?").as_deref(), Some("que horas são?"));
        assert_eq!(after_wake("Okay, cuco.").as_deref(), Some(""));
        // "cool" stays out: it is what people say, not the wake phrase.
        assert_eq!(after_wake("Okay, cool."), None);
        assert_eq!(after_wake("Okay, cool cool."), None);
        // A Spanish speaker's « OK Coucou », as Parakeet wrote it.
        assert_eq!(after_wake("Okay, coco.").as_deref(), Some(""));
        assert_eq!(after_wake("Okay, Co Co, ¿qué hora es?").as_deref(), Some("¿qué hora es?"));
        // "go go" stays out, and another assistant's wake phrase never wakes Coucou.
        assert_eq!(after_wake("Okay, go go."), None);
        assert_eq!(after_wake("Okay, Google."), None);
        assert_eq!(after_wake("on a dit coucou à Paul"), None);
        assert_eq!(after_wake("ok let's go"), None);
        assert_eq!(normalize("Ça VA, Élodie ?"), "ca va elodie");
    }

    #[test]
    fn the_question_after_what_the_spotter_heard() {
        let timed = |list: &[(&str, f64)]| list.iter().map(|&(text, start)| TimedWord { text: text.into(), start, end: start + 0.3 }).collect::<Vec<_>>();
        // Parakeet spelled the wake phrase in a way after_wake knows: its text.
        let words = timed(&[("Okay", 0.3), ("goo,", 0.6), ("what", 1.1), ("time", 1.3), ("is", 1.5), ("it?", 1.6)]);
        assert_eq!(after_spotted("Okay goo, what time is it?", &words, "", 0.5), "what time is it?");
        // It didn't ("Okay, Google"): the words once the phrase is over.
        let words = timed(&[("Okay,", 0.3), ("Google,", 0.6), ("what", 1.1), ("time", 1.3), ("is", 1.5), ("it?", 1.6)]);
        assert_eq!(after_spotted("Okay, Google, what time is it?", &words, "", 0.6), "what time is it?");
        // The wake name, spelled by Parakeet as two words.
        let words = timed(&[("So", 0.3), ("Raj,", 0.5), ("open", 0.9), ("Spotify.", 1.2)]);
        assert_eq!(after_spotted("So Raj, open Spotify.", &words, "Sivraj", 0.4), "open Spotify.");
        assert_eq!(after_spotted("So Raj.", &timed(&[("So", 0.3), ("Raj.", 0.5)]), "Sivraj", 0.4), "");
        assert_eq!(after_spotted("", &[], "", 0.5), "");
    }

    #[test]
    fn speech_is_cut_after_a_pause() {
        let mut vad = Vad::default();
        let silence = vec![0.0f32; 16_000];
        let tone: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        assert!(vad.feed(&silence).is_empty());
        assert!(vad.feed(&tone).is_empty());
        assert!(vad.in_speech());
        let out = vad.feed(&silence);
        assert_eq!(out.len(), 1);
        // The tone, a pre-roll before it and the hangover after it.
        assert!(out[0].len() > 16_000 && out[0].len() <= 16_000 + 25 * FRAME + PREROLL + 2 * FRAME);
        assert!(!vad.in_speech());
    }

    #[test]
    fn french_answers_are_spoken_in_french() {
        assert_eq!(speech_lang("C'est fait, j'ai ajouté Stripe pour toi."), Some("fr-FR"));
        assert_eq!(speech_lang("Done, Stripe is in the island."), None);
    }
}
