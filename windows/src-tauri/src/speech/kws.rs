// Fork: the wake word spotter. A 3.3M-parameter streaming model from sherpa-onnx
// (k2-fsa's keyword spotting zipformer, trained on GigaSpeech) listens for
// « OK Coucou » and the user's own wake name all the time, for a sliver of
// the CPU Parakeet takes; Parakeet only runs once it heard one (voice/mod.rs).
//
// The spotter wants its keywords as the model's word pieces (SentencePiece
// BPE, upper case English). Its bpe.model holds each piece's score, so any
// name is cut into pieces here the way SentencePiece's unigram model does:
// the split with the best total score.
//
// The model comes from k2-fsa's GitHub release as a .tar.bz2 (about 16 MB),
// checked against its SHA-256; only the five files used are kept (about 5 MB).

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use sherpa_onnx::{KeywordSpotter, KeywordSpotterConfig, OnlineStream, OnlineTransducerModelConfig};

use super::{ModelFile, ModelSet, SAMPLE_RATE};

pub const ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01-mobile.tar.bz2";
pub const ARCHIVE_SIZE: u64 = 15_667_804;
pub const ARCHIVE_SHA256: &str = "2e6ac2577310bfa2f4b6b5fab0478b868c9d0b2cb2c51b3e13b50581b588864d";

/// The files taken out of the archive (the url is the archive's).
pub static KWS: ModelSet = ModelSet {
    id: "kws-zipformer-gigaspeech-3.3M-mobile",
    files: &[
        ModelFile {
            name: "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            url: ARCHIVE_URL,
            size: 4_000_908,
            sha256: "7d5a25fbc14b423074fe0c58e1be388ccf3f1a815c649980232a0c47f81875e4",
        },
        ModelFile {
            name: "decoder-epoch-12-avg-2-chunk-16-left-64.onnx",
            url: ARCHIVE_URL,
            size: 1_063_189,
            sha256: "f61ebd3eed3773a44d088d53dfae92dbb6aec4839f4dcaee2d402414741663a3",
        },
        ModelFile {
            name: "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            url: ARCHIVE_URL,
            size: 163_380,
            sha256: "eae9da0c7e1e6c6a3f4cc42d167899c388f6c6701b94cb96320e4f55df79624c",
        },
        ModelFile {
            name: "tokens.txt",
            url: ARCHIVE_URL,
            size: 5_006,
            sha256: "fd2ded4050a55d2b1578870ba8697d02371980217806b7558bd0a5cc60f3ba53",
        },
        ModelFile {
            name: "bpe.model",
            url: ARCHIVE_URL,
            size: 244_837,
            sha256: "c8a2a0129c4ab8e463164c142f82d25649661b122c8cd0b7aab5c9e80b90ad24",
        },
    ],
};

/// Above this probability a keyword counts (sherpa-onnx's default is 0.25):
/// a little lower, for accents the model wasn't trained on.
const THRESHOLD: f32 = 0.2;
const SPOTTER_ON: bool = false;
/// How much each keyword piece is favoured while decoding (default 1.0).
const BOOST: f32 = 1.5;

const PREFIXES: [&str; 3] = ["OK", "OKAY", "HEY"];
/// « Coucou » as English spellings of its sound, and as Parakeet wrote it
/// for the user's accent ("goo", "goo goo", "gugu", "kuku", "cuckoo").
const COUCOU: [&str; 9] = ["COUCOU", "COO COO", "KOO KOO", "KUKU", "CUCKOO", "COCO", "GOO GOO", "GUGU", "GOO"];

/// Takes the files out of the downloaded archive, each checked against its size
/// and SHA-256.
pub(super) fn extract(archive: &Path) -> Result<(), String> {
    let dir = KWS.dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(std::io::BufReader::new(file)));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let Some(file) = KWS.files.iter().find(|f| path.file_name().and_then(|n| n.to_str()) == Some(f.name)) else { continue };
        let mut bytes = Vec::with_capacity(file.size as usize);
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
        if bytes.len() as u64 != file.size || super::hex(digest.as_ref()) != file.sha256 {
            return Err(format!("{}: the file that came in is not the expected one", file.name));
        }
        std::fs::write(dir.join(file.name), &bytes).map_err(|e| e.to_string())?;
    }
    if KWS.is_present() {
        Ok(())
    } else {
        Err("the keyword spotter's archive is incomplete".into())
    }
}

// ── Keywords ──────────────────────────────────────────────────────────────────

enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
    Fixed64,
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i)?;
        *i += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// The fields of a protobuf message, as (number, value). None when it isn't one.
fn fields(b: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let key = varint(b, &mut i)?;
        let value = match key & 7 {
            0 => Field::Varint(varint(b, &mut i)?),
            1 => {
                b.get(i..i + 8)?;
                i += 8;
                Field::Fixed64
            }
            2 => {
                let n = varint(b, &mut i)? as usize;
                let v = b.get(i..i.checked_add(n)?)?;
                i += n;
                Field::Bytes(v)
            }
            5 => {
                let v = b.get(i..i + 4)?;
                i += 4;
                Field::Fixed32(v.try_into().ok()?)
            }
            _ => return None,
        };
        out.push((key >> 3, value));
    }
    Some(out)
}

/// The word pieces the spotter knows, with their scores: SentencePiece's normal
/// pieces (bpe.model: ModelProto, field 1 the pieces, each with its text,
/// score and type) that tokens.txt has too, so every keyword line only holds
/// tokens the spotter can find (it stops the program on one it can't).
pub fn vocab(model: &[u8], tokens: &str) -> Option<HashMap<String, f32>> {
    let known: HashSet<&str> = tokens.lines().filter_map(|l| l.split_whitespace().next()).collect();
    let mut out = HashMap::new();
    for (number, value) in fields(model)? {
        let (1, Field::Bytes(piece)) = (number, value) else { continue };
        let (mut text, mut score, mut kind) = (None, 0.0f32, 1u64);
        for (number, value) in fields(piece)? {
            match (number, value) {
                (1, Field::Bytes(t)) => text = std::str::from_utf8(t).ok(),
                (2, Field::Fixed32(s)) => score = f32::from_le_bytes(s),
                (3, Field::Varint(k)) => kind = k,
                _ => {}
            }
        }
        // 1: normal. Not <unk>, <blk> or the control pieces.
        if let Some(text) = text.filter(|t| kind == 1 && known.contains(t)) {
            out.insert(text.to_string(), score);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// One upper case word as the model's pieces, "▁" marking its start: the split
/// with the best total score (SentencePiece's unigram Viterbi).
pub fn encode_word(word: &str, vocab: &HashMap<String, f32>) -> Option<Vec<String>> {
    let chars: Vec<char> = std::iter::once('▁').chain(word.chars()).collect();
    let n = chars.len();
    // For each end: the best score so far and where its last piece starts.
    let mut best: Vec<Option<(f32, usize)>> = vec![None; n + 1];
    best[0] = Some((0.0, 0));
    for end in 1..=n {
        for start in 0..end {
            let Some((base, _)) = best[start] else { continue };
            let piece: String = chars[start..end].iter().collect();
            if let Some(&score) = vocab.get(&piece) {
                if best[end].is_none_or(|(b, _)| base + score > b) {
                    best[end] = Some((base + score, start));
                }
            }
        }
    }
    best[n]?;
    let mut pieces = Vec::new();
    let mut end = n;
    while end > 0 {
        let (_, start) = best[end]?;
        pieces.push(chars[start..end].iter().collect());
        end = start;
    }
    pieces.reverse();
    Some(pieces)
}

/// A line of the spotter's keywords: the pieces of `phrase` (upper case words),
/// then its name after "@", spaces as "_".
pub fn keyword_line(phrase: &str, vocab: &HashMap<String, f32>) -> Option<String> {
    let mut tokens = Vec::new();
    for word in phrase.split_whitespace() {
        tokens.extend(encode_word(word, vocab)?);
    }
    if tokens.is_empty() {
        return None;
    }
    Some(format!("{} @{}", tokens.join(" "), phrase.split_whitespace().collect::<Vec<_>>().join("_")))
}

/// « OK Coucou », « Okay Coucou », « Hey Coucou », each way of writing Coucou.
pub fn coucou_phrases() -> Vec<String> {
    PREFIXES.iter().flat_map(|p| COUCOU.iter().map(move |c| format!("{p} {c}"))).collect()
}

/// The user's wake name, alone and after OK, Okay or Hey: the keyword lines.
/// Some("") without a name; None when it can't be spelled in the model's
/// letters (Parakeet listens instead then).
pub fn name_keywords(name: &str, vocab: &HashMap<String, f32>) -> Option<String> {
    let name = crate::voice::wake::normalize(name).to_uppercase();
    if name.is_empty() {
        return Some(String::new());
    }
    if !name.chars().all(|c| c.is_ascii_uppercase() || c == ' ') {
        return None;
    }
    let phrases = std::iter::once(name.clone()).chain(PREFIXES.iter().map(|p| format!("{p} {name}")));
    phrases.map(|p| keyword_line(&p, vocab)).collect::<Option<Vec<_>>>().map(|lines| lines.join("\n"))
}

// ── Listening ─────────────────────────────────────────────────────────────────

/// A wake phrase the spotter heard.
pub struct Heard {
    /// "OK COUCOU", "HEY SIVRAJ"…
    pub keyword: String,
    /// How long it took to say, in seconds (first piece to last).
    pub spoken: f64,
}

pub struct Spotter {
    kws: KeywordSpotter,
    stream: OnlineStream,
    vocab: HashMap<String, f32>,
    name: String,
    name_ok: bool,
}

impl Spotter {
    /// The spotter, when its model is downloaded and loads.
    pub fn load() -> Option<Spotter> {
        // Fork: off. This model's encoder aborts onnxruntime on its first decode
        // (Reshape '/downsample/Reshape_1': {17,1,128} to {8,2,1,128}), which
        // kills Coucou. Parakeet listens until a model is checked running.
        if !SPOTTER_ON {
            return None;
        }
        if !KWS.is_present() {
            return None;
        }
        let vocab = vocab(&std::fs::read(KWS.dir().join("bpe.model")).ok()?, &std::fs::read_to_string(KWS.dir().join("tokens.txt")).ok()?)?;
        let lines = coucou_phrases().iter().map(|p| keyword_line(p, &vocab)).collect::<Option<Vec<_>>>()?;
        let mut config = KeywordSpotterConfig::default();
        config.model_config.transducer = OnlineTransducerModelConfig {
            encoder: Some(KWS.path(KWS.files[0].name)),
            decoder: Some(KWS.path(KWS.files[1].name)),
            joiner: Some(KWS.path(KWS.files[2].name)),
        };
        config.model_config.tokens = Some(KWS.path("tokens.txt"));
        config.model_config.num_threads = 1;
        config.keywords_threshold = THRESHOLD;
        config.keywords_score = BOOST;
        config.keywords_buf = Some(lines.join("\n"));
        let kws = KeywordSpotter::create(&config)?;
        let stream = kws.create_stream();
        Some(Spotter { kws, stream, vocab, name: String::new(), name_ok: true })
    }

    /// Listens for the user's wake name too, from a new stream when it changed.
    /// False when the name can't be spelled for the model: Parakeet listens then.
    pub fn set_name(&mut self, name: &str) -> bool {
        if name != self.name {
            self.name = name.to_string();
            let lines = name_keywords(name, &self.vocab);
            self.name_ok = lines.is_some();
            self.stream = match lines.as_deref() {
                Some(l) if !l.is_empty() => self.kws.create_stream_with_keywords(l),
                _ => self.kws.create_stream(),
            };
        }
        self.name_ok
    }

    /// Feeds 16 kHz samples; the wake phrase, when it was just heard.
    pub fn feed(&mut self, samples: &[f32]) -> Option<Heard> {
        self.stream.accept_waveform(SAMPLE_RATE as i32, samples);
        let mut heard = None;
        while self.kws.is_ready(&self.stream) {
            self.kws.decode(&self.stream);
            let Some(r) = self.kws.get_result(&self.stream).filter(|r| !r.keyword.is_empty()) else { continue };
            self.kws.reset(&self.stream);
            let spoken = match (r.timestamps.first(), r.timestamps.last()) {
                (Some(a), Some(b)) => f64::from(b - a).max(0.0),
                _ => 0.0,
            };
            heard = Some(Heard { keyword: r.keyword.replace('_', " "), spoken });
        }
        heard
    }

    /// Forgets a wake phrase begun (Coucou speaks, or dictation took the microphone).
    pub fn reset(&mut self) {
        self.kws.reset(&self.stream);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SentencePiece entry, as bpe.model writes it.
    fn piece(text: &str, score: f32, kind: u8) -> Vec<u8> {
        let mut p = vec![0x0a, text.len() as u8];
        p.extend(text.as_bytes());
        p.push(0x15);
        p.extend(score.to_le_bytes());
        p.extend([0x18, kind]);
        let mut out = vec![0x0a, p.len() as u8];
        out.extend(p);
        out
    }

    fn letters() -> HashMap<String, f32> {
        std::iter::once("▁".to_string()).chain(('A'..='Z').map(String::from)).map(|p| (p, -1.0)).collect()
    }

    #[test]
    fn the_pieces_come_out_of_the_sentencepiece_model() {
        let mut model = piece("<unk>", 0.0, 2);
        model.extend(piece("<blk>", 0.0, 4));
        model.extend(piece("▁HE", -5.5, 1));
        model.extend(piece("LL", -6.25, 1));
        model.extend(piece("ZZ", -1.0, 1));
        // The trainer's settings, a field to skip.
        model.extend([0x12, 3, 0x08, 0x96, 0x01]);
        let pieces = vocab(&model, "<blk> 0\n<unk> 2\n▁HE 3\nLL 4\n").unwrap();
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        assert_eq!(pieces["▁HE"], -5.5);
        assert_eq!(pieces["LL"], -6.25);
        assert!(vocab(b"\x0a\x05ab", "").is_none());
    }

    #[test]
    fn a_word_is_split_with_the_best_score_not_the_longest_piece() {
        let vocab: HashMap<String, f32> = [("▁", -1.0), ("▁A", -5.0), ("AB", -1.0), ("A", -3.0), ("B", -1.0)].into_iter().map(|(p, s)| (p.to_string(), s)).collect();
        assert_eq!(encode_word("AB", &vocab).unwrap(), ["▁", "AB"]);
        assert_eq!(encode_word("BA", &vocab).unwrap(), ["▁", "B", "A"]);
        assert!(encode_word("C", &vocab).is_none());
    }

    #[test]
    fn keywords_are_pieces_then_their_name() {
        let vocab = letters();
        assert_eq!(keyword_line("OK COUCOU", &vocab).unwrap(), "▁ O K ▁ C O U C O U @OK_COUCOU");
        assert!(keyword_line("", &vocab).is_none());
        let all = coucou_phrases();
        assert_eq!(all.len(), PREFIXES.len() * COUCOU.len());
        assert!(all.contains(&"HEY GOO GOO".to_string()));
        assert!(all.iter().all(|p| keyword_line(p, &vocab).is_some()));
    }

    #[test]
    fn the_wake_name_alone_or_after_ok_okay_hey() {
        let vocab = letters();
        let lines = name_keywords("Sivraj", &vocab).unwrap();
        let names: Vec<&str> = lines.lines().map(|l| l.rsplit('@').next().unwrap()).collect();
        assert_eq!(names, ["SIVRAJ", "OK_SIVRAJ", "OKAY_SIVRAJ", "HEY_SIVRAJ"]);
        assert!(name_keywords("Siv Raj", &vocab).unwrap().contains("▁ S I V ▁ R A J @HEY_SIV_RAJ"));
        assert_eq!(name_keywords("Élodie", &vocab).unwrap().lines().next().unwrap(), "▁ E L O D I E @ELODIE");
        assert_eq!(name_keywords("  ", &vocab).as_deref(), Some(""));
        assert!(name_keywords("Сергей", &vocab).is_none());
        assert!(name_keywords("R2D2", &vocab).is_none());
    }

    #[test]
    fn the_archive_is_pinned() {
        assert_eq!(ARCHIVE_SHA256.len(), 64);
        assert!(ARCHIVE_URL.starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/"));
        assert!(KWS.total_size() < 6_000_000);
        assert!(KWS.files.iter().all(|f| f.sha256.len() == 64));
    }
}
