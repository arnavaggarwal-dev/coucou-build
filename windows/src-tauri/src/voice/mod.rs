// « OK Coucou » on Windows and Linux: say it, then ask anything. Port of the
// Mac's Voice/ (VoiceEngine.swift and its friends).
//
// While it is on, the microphone is open and a cheap energy detector cuts what
// you say into stretches; only a stretch of speech goes to Parakeet, on this
// computer, and only a stretch that starts with « OK Coucou » goes further:
// what you said after it goes to Claude with your own key (brain.rs), never
// the audio. Mochi shows it all in the pill at the bottom of the screen —
// listening, thinking, then the answer, said out loud by the system's voice
// (the pill's speechSynthesis) or ElevenLabs with your key.
//
// It stops listening while you dictate, while a call is recorded and while it
// speaks itself.
//
// Fork: with the wake word spotter downloaded (speech/kws.rs), a small model
// listens for « OK Coucou » instead, and Parakeet only runs on the stretch of
// speech it heard it in. Without it, Parakeet listens as above.

pub mod brain;
pub mod hands;
pub mod wake;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::flow::pill;
use crate::speech::{self, audio};

/// What the pill shows of a conversation.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceView {
    /// "listening", "thinking", "speaking".
    pub phase: String,
    /// What you said (after « OK Coucou »).
    pub heard: String,
    /// Coucou's answer.
    pub answer: String,
}

struct Running {
    stop: Arc<AtomicBool>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// Rust waits on these for the island's answers and the end of speech.
fn pending() -> &'static Mutex<HashMap<u64, mpsc::Sender<String>>> {
    static P: OnceLock<Mutex<HashMap<u64, mpsc::Sender<String>>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Whether « OK Coucou » can run: the voice model and a Claude key.
pub fn requirements_met() -> bool {
    // Fork: or through Claude Code, without a key.
    speech::is_ready() && crate::claude::ready()
}

/// Starts or stops listening to follow the preference.
pub fn sync(app: &AppHandle) {
    let wanted = crate::flow::get(app).is_some_and(|f| f.store.lock().unwrap().prefs.voice);
    let mut running = RUNNING.lock().unwrap();
    match (wanted && requirements_met(), running.is_some()) {
        (true, false) => {
            let stop = Arc::new(AtomicBool::new(false));
            let app2 = app.clone();
            let stop2 = stop.clone();
            std::thread::Builder::new().name("coucou-voice".into()).spawn(move || run(app2, stop2)).ok();
            *running = Some(Running { stop });
            speech::preload();
            crate::log::line("voice: « OK Coucou » listening");
        }
        (false, true) => {
            if let Some(r) = running.take() {
                r.stop.store(true, Ordering::Relaxed);
            }
            let dictation = crate::flow::get(app).is_some_and(|f| f.store.lock().unwrap().prefs.enabled);
            if !dictation && !crate::notes::is_recording(app) {
                speech::unload();
            }
            crate::log::line("voice: « OK Coucou » off");
        }
        _ => {}
    }
}

/// « OK Coucou » is listening (the voice model stays loaded).
pub fn is_listening() -> bool {
    RUNNING.lock().unwrap().is_some()
}

/// Starts again on another microphone.
pub fn restart(app: &AppHandle) {
    if let Some(r) = RUNNING.lock().unwrap().take() {
        r.stop.store(true, Ordering::Relaxed);
    }
    sync(app);
}

fn show(app: &AppHandle, view: Option<VoiceView>) {
    pill::update(app, |s| s.voice = view);
}

enum Mode {
    /// Waiting for « OK Coucou ».
    Wake,
    /// Heard « OK Coucou » alone: what comes next is the question.
    Command { text: String, until: Instant },
    /// Coucou asked something back: an answer comes without « OK Coucou ».
    FollowUp { until: Instant },
}

fn run(app: AppHandle, stop: Arc<AtomicBool>) {
    let mic = crate::flow::get(&app).map(|f| f.store.lock().unwrap().prefs.mic.clone()).unwrap_or_default();
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let capture = audio::Capture::start(audio::Source::Mic(if mic.is_empty() { None } else { Some(mic) }), move |s| {
        let _ = tx.send(s.to_vec());
    });
    let mut capture = match capture {
        Ok(c) => c,
        Err(err) => {
            crate::log::line(format!("voice: microphone: {err}"));
            *RUNNING.lock().unwrap() = None;
            return;
        }
    };
    let mut vad = wake::Vad::default();
    let mut mode = Mode::Wake;
    let mut brain = brain::Brain::default();
    let mut hide_at: Option<Instant> = None;
    // Silence for the question that follows « OK Coucou » (flow/hush.rs).
    let mut hush: Option<crate::flow::hush::Guard> = None;
    let quiet = || crate::flow::get(&app).is_some_and(|f| f.store.lock().unwrap().prefs.mute_others);
    // Fork: the user's own wake name, read each time so a change applies at once.
    let wake_name = || crate::flow::get(&app).map(|f| f.store.lock().unwrap().prefs.voice_name.clone()).unwrap_or_default();
    // Fork: the wake word spotter, when its model is there (else Parakeet listens).
    // Fork: Claude Code started ahead, so the first question doesn't wait ~5 s for it.
    brain::prewarm(&app);
    let mut spotter = speech::kws::Spotter::load();
    if spotter.is_none() && speech::kws::KWS.is_present() {
        crate::log::line("voice: the keyword spotter could not be loaded");
    }
    let mut by_spotter: Option<bool> = None;
    // How long the wake phrase the spotter heard took to say, until Parakeet has
    // the stretch of speech it is in.
    let mut spotted: Option<f64> = None;
    // The last stretch of speech while waiting, in case the spotter hears the
    // wake phrase in it only once it ended.
    let mut last: Option<(Vec<f32>, Instant)> = None;
    while !stop.load(Ordering::Relaxed) {
        // Listening for a question or an answer: the other apps are quiet.
        let asking = matches!(mode, Mode::Command { .. } | Mode::FollowUp { .. });
        if asking && hush.is_none() {
            hush = crate::flow::hush::hush(quiet());
        } else if !asking {
            hush = None;
        }
        let chunk = match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let now = Instant::now();
        // The pill's last answer goes away after a while.
        if hide_at.is_some_and(|t| now > t) {
            hide_at = None;
            show(&app, None);
        }
        match &mode {
            // Fork: not while the user is still speaking: a sentence begun in time counts.
            Mode::Command { until, .. } | Mode::FollowUp { until } if now > *until && !vad.in_speech() => {
                mode = Mode::Wake;
                vad.hangover = 25;
                // Fork: the answer stays a moment longer, then goes.
                hide_at = Some(now + Duration::from_secs(3));
            }
            _ => {}
        }
        // Dictation and calls have the microphone: Coucou doesn't listen meanwhile.
        if pill::dictating(&app) || crate::notes::is_recording(&app) {
            vad.reset();
            spotted = None;
            if let Some(s) = spotter.as_mut() {
                s.reset();
            }
            continue;
        }
        let Some(chunk) = chunk else { continue };
        // Fork: the spotter listens for the wake phrase while it can spell the wake name.
        let name = wake_name();
        let spotting = spotter.as_mut().is_some_and(|s| s.set_name(&name));
        if by_spotter != Some(spotting) {
            by_spotter = Some(spotting);
            crate::log::line(if spotting { "voice: wake word by keyword spotter" } else { "voice: wake word by Parakeet" });
        }
        let heard_now = if spotting { spotter.as_mut().and_then(|s| s.feed(&chunk)) } else { None };
        let mut segments = vad.feed(&chunk);
        if spotting && matches!(mode, Mode::Wake) {
            if let Some(h) = heard_now {
                crate::log::line(format!("voice: keyword heard: {}", h.keyword));
                spotted = Some(h.spoken);
            }
            if spotted.is_none() {
                // Nothing heard: Parakeet doesn't run.
                if let Some(s) = segments.pop() {
                    last = Some((s, now));
                }
                continue;
            }
            if segments.is_empty() && !vad.in_speech() {
                // The stretch it was heard in ended a moment before: that one. Else
                // the question comes next.
                match last.take().filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(2)) {
                    Some((s, _)) => segments.push(s),
                    None => {
                        spotted = None;
                        hide_at = None;
                        show(&app, Some(VoiceView { phase: "listening".into(), heard: String::new(), answer: String::new() }));
                        mode = Mode::Command { text: String::new(), until: now + Duration::from_secs(7) };
                        vad.hangover = 40;
                        continue;
                    }
                }
            }
        }
        for segment in segments {
            // Fork: the stretch the spotter heard the wake phrase in.
            let woke = matches!(mode, Mode::Wake) && spotted.is_some();
            if segment.len() < speech::SAMPLE_RATE as usize * 35 / 100 && !woke {
                continue;
            }
            let Some(transcript) = speech::transcribe(&segment) else { continue };
            let heard = transcript.text.trim().to_string();
            if heard.is_empty() && !woke {
                continue;
            }
            let rest = match spotted.take().filter(|_| woke) {
                Some(spoken) => Some(wake::after_spotted(&heard, &transcript.words, &name, spoken)),
                None if matches!(mode, Mode::Wake) => wake::after_wake_named(&heard, &name),
                None => None,
            };
            let question = match &mut mode {
                Mode::Wake => match rest {
                    Some(rest) => {
                        crate::log::line("voice: « OK Coucou » heard");
                        hide_at = None;
                        if crate::flow::text::word_count(&rest) >= 2 {
                            Some(rest)
                        } else {
                            show(&app, Some(VoiceView { phase: "listening".into(), heard: rest.clone(), answer: String::new() }));
                            mode = Mode::Command { text: rest, until: now + Duration::from_secs(7) };
                            // A question may come with pauses in it.
                            vad.hangover = 40;
                            None
                        }
                    }
                    None => {
                        // Fork: how Parakeet wrote what was said, so a wake phrase it spells
                        // in a way after_wake doesn't know can be added. The first words only.
                        let start: Vec<&str> = heard.split_whitespace().take(4).collect();
                        crate::log::line(format!("voice: no wake phrase in \"{}\"", start.join(" ")));
                        None
                    }
                },
                Mode::Command { text, .. } => {
                    let full = format!("{text} {heard}").trim().to_string();
                    Some(full)
                }
                Mode::FollowUp { .. } => Some(heard),
            };
            let Some(question) = question else { continue };
            // Fork: a new question asked over Coucou's answer comes round again here.
            let mut next = Some(question);
            while let Some(question) = next.take() {
                mode = Mode::Wake;
                vad.hangover = 25;
                show(&app, Some(VoiceView { phase: "thinking".into(), heard: question.clone(), answer: String::new() }));
                let reply = brain.respond(&app, &question);
                // Fork: a Claude Code ready for the next question.
                brain::prewarm(&app);
                let answer = reply.as_ref().map(|r| r.text.clone()).unwrap_or_default();
                if answer.is_empty() {
                    let done = reply.is_some_and(|r| r.acted);
                    show(&app, Some(VoiceView {
                        phase: "speaking".into(),
                        heard: question,
                        answer: if done { "✓".into() } else { crate::i18n::t("Coucou couldn't answer: check your Claude key in Notch → Chat.") },
                    }));
                    hide_at = Some(Instant::now() + Duration::from_secs(5));
                    break;
                }
                show(&app, Some(VoiceView { phase: "speaking".into(), heard: question.clone(), answer: answer.clone() }));
                let barge = speak_listening(&app, &answer, &rx, &mut vad, &name, &stop, if spotting { spotter.as_mut() } else { None });
                vad.reset();
                if let Some(s) = spotter.as_mut() {
                    s.reset();
                }
                // Drop what the microphone heard of Coucou's own voice.
                while rx.try_recv().is_ok() {}
                match barge {
                    // The wake phrase alone: the question comes next.
                    Some(rest) if rest.trim().is_empty() => {
                        show(&app, Some(VoiceView { phase: "listening".into(), heard: String::new(), answer: String::new() }));
                        mode = Mode::Command { text: String::new(), until: Instant::now() + Duration::from_secs(7) };
                        vad.hangover = 40;
                    }
                    Some(rest) if is_stop(&rest) => show(&app, None),
                    Some(rest) => next = Some(rest),
                    None => {
                        // Fork: what is said within 2 s of the answer needs no wake
                        // phrase (8 s when Coucou asked something back).
                        let wait = if answer.trim_end().ends_with('?') { 8 } else { 2 };
                        mode = Mode::FollowUp { until: Instant::now() + Duration::from_secs(wait) };
                        vad.hangover = 40;
                        show(&app, Some(VoiceView { phase: "listening".into(), heard: String::new(), answer }));
                    }
                }
            }
        }
    }
    capture.stop();
    show(&app, None);
}

// ── Speaking ──────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Say {
    id: u64,
    text: String,
    lang: Option<&'static str>,
    /// ElevenLabs' MP3, base64.
    audio: Option<String>,
    gender: String,
}

/// Fork: says `text` and keeps listening while it does. Coucou's own voice comes
/// back through the microphone, so only the wake phrase cuts it short: then the
/// pill stops talking and what was said after the wake phrase comes back (maybe
/// nothing). None when it finished, ran out of time or says nothing aloud.
fn speak_listening(
    app: &AppHandle,
    text: &str,
    mic: &mpsc::Receiver<Vec<f32>>,
    vad: &mut wake::Vad,
    name: &str,
    stop: &AtomicBool,
    mut spotter: Option<&mut speech::kws::Spotter>,
) -> Option<String> {
    let (output, gender) = crate::flow::get(app)
        .map(|f| {
            let p = &f.store.lock().unwrap().prefs;
            (p.voice_output.clone(), p.voice_gender.clone())
        })
        .unwrap_or_else(|| ("system".into(), "female".into()));
    if output == "off" {
        return None;
    }
    let audio = if output == "elevenlabs" { elevenlabs(text, &gender).map(|mp3| base64(&mp3)) } else { None };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, done) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    let _ = app.emit_to(pill::LABEL, "voice-say", Say { id, text: text.into(), lang: wake::speech_lang(text), audio, gender });
    let words = crate::flow::text::word_count(text) as u64;
    let until = Instant::now() + Duration::from_millis(4000 + words * 600);
    vad.reset();
    let mut barge = None;
    while barge.is_none() && !stop.load(Ordering::Relaxed) && Instant::now() < until && done.try_recv().is_err() {
        let Ok(chunk) = mic.recv_timeout(Duration::from_millis(100)) else { continue };
        // Fork: the spotter hears the wake phrase over Coucou's voice, Parakeet
        // only runs on the stretch of speech it is in. Coucou stops at once.
        if let Some(s) = spotter.as_deref_mut() {
            vad.feed(&chunk);
            if let Some(h) = s.feed(&chunk) {
                crate::log::line(format!("voice: keyword heard: {}", h.keyword));
                let _ = app.emit_to(pill::LABEL, "voice-stop", id);
                barge = Some(rest_of_stretch(mic, vad, name, stop));
            }
            continue;
        }
        for segment in vad.feed(&chunk) {
            if segment.len() < speech::SAMPLE_RATE as usize * 35 / 100 {
                continue;
            }
            let Some(heard) = speech::transcribe(&segment).map(|t| t.text.trim().to_string()) else { continue };
            if let Some(rest) = wake::after_wake_named(&heard, name) {
                barge = Some(rest);
                break;
            }
        }
    }
    pending().lock().unwrap().remove(&id);
    if barge.is_some() {
        crate::log::line("voice: interrupted");
        let _ = app.emit_to(pill::LABEL, "voice-stop", id);
    }
    barge
}

/// Fork: once the spotter heard the wake phrase over Coucou's voice, the rest
/// of the stretch of speech it is in, through Parakeet: what was said after the
/// wake phrase. Empty when Parakeet spells the phrase some other way (that
/// stretch holds Coucou's own words too) or it already ended: the question
/// comes next.
fn rest_of_stretch(mic: &mpsc::Receiver<Vec<f32>>, vad: &mut wake::Vad, name: &str, stop: &AtomicBool) -> String {
    let until = Instant::now() + Duration::from_secs(14);
    while vad.in_speech() && !stop.load(Ordering::Relaxed) && Instant::now() < until {
        let Ok(chunk) = mic.recv_timeout(Duration::from_millis(100)) else { continue };
        if let Some(segment) = vad.feed(&chunk).pop() {
            let heard = speech::transcribe(&segment).map(|t| t.text).unwrap_or_default();
            return wake::after_wake_named(heard.trim(), name).unwrap_or_default();
        }
    }
    String::new()
}

/// Fork: what, said after the wake phrase over Coucou's answer, only stops it.
fn is_stop(rest: &str) -> bool {
    matches!(
        wake::normalize(rest).as_str(),
        "stop" | "stop it" | "stop talking" | "cancel" | "shut up" | "be quiet" | "quiet" | "enough" | "thats enough" | "never mind" | "nevermind" | "arrete" | "tais toi" | "chut"
    )
}

/// The pill says it has finished speaking (`id`), or the island answers a question.
#[tauri::command]
pub fn voice_done(id: u64, text: Option<String>) {
    if let Some(tx) = pending().lock().unwrap().remove(&id) {
        let _ = tx.send(text.unwrap_or_default());
    }
}

/// Where the webview has no voice (WebKitGTK often): speech-dispatcher or
/// espeak-ng, when installed.
#[tauri::command]
pub async fn voice_say_native(text: String, lang: Option<String>) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "linux")]
        {
            let lang = lang.unwrap_or_default();
            let short = lang.split('-').next().unwrap_or("").to_string();
            if let Some(spd) = crate::platform::find_on_path("spd-say") {
                let mut cmd = std::process::Command::new(spd);
                cmd.arg("-w");
                if !short.is_empty() {
                    cmd.args(["-l", &short]);
                }
                return cmd.arg(&text).status().is_ok_and(|s| s.success());
            }
            if let Some(espeak) = crate::platform::find_on_path("espeak-ng") {
                let mut cmd = std::process::Command::new(espeak);
                if !short.is_empty() {
                    cmd.args(["-v", &short]);
                }
                return cmd.arg(&text).status().is_ok_and(|s| s.success());
            }
            false
        }
        #[cfg(windows)]
        {
            let _ = (text, lang);
            false
        }
    })
    .await
    .unwrap_or(false)
}

/// ElevenLabs' MP3 for `text`, with the user's key; None and the system voice speaks.
fn elevenlabs(text: &str, gender: &str) -> Option<Vec<u8>> {
    let key = crate::secrets::get("elevenlabs-api-key")?;
    tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().ok()?;
        let voices: Value = client.get("https://api.elevenlabs.io/v1/voices").header("xi-api-key", &key).send().await.ok()?.json().await.ok()?;
        let voice = pick_voice(voices["voices"].as_array()?, gender)?;
        let response = client
            .post(format!("https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format=mp3_44100_128"))
            .header("xi-api-key", &key)
            .header("accept", "audio/mpeg")
            .json(&json!({ "text": text, "model_id": "eleven_flash_v2_5" }))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            crate::log::line(format!("voice: ElevenLabs {}", response.status()));
            return None;
        }
        Some(response.bytes().await.ok()?.to_vec())
    })
}

/// First English voice of the gender (a young one first for a man); else any
/// voice of the gender; else the first one. Same choice as the Mac.
pub fn pick_voice(voices: &[Value], gender: &str) -> Option<String> {
    let label = |v: &Value, k: &str| v["labels"][k].as_str().unwrap_or("").to_lowercase();
    let english = |v: &Value| {
        let lang = label(v, "language");
        if !lang.is_empty() {
            return lang.starts_with("en");
        }
        let accent = label(v, "accent");
        accent.is_empty() || ["american", "british", "australian", "irish", "english", "us", "uk"].iter().any(|a| accent.contains(a))
    };
    let of_gender: Vec<&Value> = voices.iter().filter(|v| label(v, "gender") == gender).collect();
    let english_ones: Vec<&&Value> = of_gender.iter().filter(|v| english(v)).collect();
    let young = if gender == "male" { english_ones.iter().find(|v| label(v, "age").contains("young")).copied() } else { None };
    let v = young.or_else(|| english_ones.first().copied()).copied().or_else(|| of_gender.first().copied()).or_else(|| voices.first())?;
    v["voice_id"].as_str().map(String::from)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

// ── The tools ─────────────────────────────────────────────────────────────────

/// Asks the island (it knows the pills and the services' data) and waits for its answer.
pub fn ask_island(app: &AppHandle, kind: &str, input: Value) -> Option<String> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    let _ = app.emit_to(crate::island::WINDOW_LABEL, "voice-ask", json!({ "id": id, "kind": kind, "input": input }));
    let answer = rx.recv_timeout(Duration::from_secs(5)).ok();
    pending().lock().unwrap().remove(&id);
    answer
}

/// Runs one of Claude's tools: what goes back to Claude, and whether something changed.
pub fn run_tool(app: &AppHandle, name: &str, input: &Value) -> (String, bool) {
    match name {
        "pills" => {
            let answer = ask_island(app, "pills", input.clone()).unwrap_or_else(|| "the island did not answer".into());
            let acted = input["action"].as_str() != Some("list") && !answer.contains("unknown");
            (answer, acted)
        }
        "service_info" => (ask_island(app, "info", json!({})).unwrap_or_else(|| "no data".into()), false),
        "music" => music(app, input),
        "open_app" => open_app(input["name"].as_str().unwrap_or("")),
        // Fork: a web page in the default browser; http and https only.
        "open_link" => {
            let url = input["url"].as_str().unwrap_or("").trim();
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return ("Only http or https addresses can be opened.".into(), false);
            }
            crate::platform::open_url(url);
            (format!("{url} opened in the default browser"), true)
        }
        // Fork: eyes and hands on the screen (hands.rs).
        "look_at_screen" | "click" | "type_text" | "press_keys" | "scroll" => {
            let xy = (input["x"].as_f64(), input["y"].as_f64());
            let done = match name {
                "look_at_screen" => hands::look(),
                "click" => match xy {
                    (Some(x), Some(y)) if x >= 0.0 && y >= 0.0 => {
                        hands::click(x, y, input["button"] == "right", input["double"].as_bool().unwrap_or(false))
                    }
                    _ => Err("click needs x and y, pixels of the last screenshot.".into()),
                },
                "type_text" => hands::type_text(input["text"].as_str().unwrap_or("")),
                "press_keys" => hands::press_keys(input["keys"].as_str().unwrap_or("")),
                _ => hands::scroll(
                    xy.0.zip(xy.1),
                    input["direction"] != "up",
                    input["amount"].as_i64().unwrap_or(5) as i32,
                ),
            };
            match done {
                Ok(said) => (said, name != "look_at_screen"),
                Err(err) => {
                    crate::log::line(format!("voice: {name} failed: {err}"));
                    (err, false)
                }
            }
        }
        "prepare_email" => {
            let to = input["recipient"].as_str().unwrap_or("").trim().to_string();
            if !to.contains('@') {
                return ("No email address: ask the user to spell it.".into(), false);
            }
            let enc = |s: &str| -> String {
                s.bytes()
                    .map(|b| match b {
                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                        _ => format!("%{b:02X}"),
                    })
                    .collect()
            };
            let url = format!(
                "mailto:{}?subject={}&body={}",
                enc(&to).replace("%40", "@"),
                enc(input["subject"].as_str().unwrap_or("")),
                enc(input["body"].as_str().unwrap_or(""))
            );
            crate::platform::open_url(&url);
            (format!("The mail app opened with the email to {to}. Nothing is sent until the user sends it."), true)
        }
        _ => (format!("unknown tool {name}"), false),
    }
}

fn music(app: &AppHandle, input: &Value) -> (String, bool) {
    let action = input["action"].as_str().unwrap_or("");
    let (control, value) = match action {
        "play_pause" => ("playPause", None),
        "next" => ("next", None),
        "previous" => ("previous", None),
        "set_volume" => ("volume", Some(input["volume"].as_f64().unwrap_or(50.0).clamp(0.0, 100.0))),
        "search" => {
            let q = input["query"].as_str().unwrap_or("").trim();
            if q.is_empty() {
                return ("missing query".into(), false);
            }
            let encoded: String = q.chars().map(|c| if c.is_alphanumeric() { c.to_string() } else { "%20".into() }).collect();
            crate::platform::open_url(&format!("spotify:search:{encoded}"));
            return (format!("Spotify opened on a search for {q}: the user picks what to play."), true);
        }
        _ => return ("unknown action".into(), false),
    };
    let app2 = app.clone();
    let done = tauri::async_runtime::block_on(crate::spotify::spotify_control(app2, control.into(), value));
    if done {
        ("done".into(), true)
    } else {
        ("Spotify is not running or not playing: tell the user to open it.".into(), false)
    }
}

/// Opens an app whose name matches: a Start menu shortcut on Windows, a
/// .desktop entry on Linux. Nothing else is ever run.
fn open_app(name: &str) -> (String, bool) {
    let wanted = wake::normalize(name);
    if wanted.is_empty() {
        return ("no name".into(), false);
    }
    // Fork: already open? Switch to its window instead of starting it again.
    if let Some(title) = crate::platform::focus_app_named(&wanted) {
        return (format!("Switched to the open window \"{title}\"."), true);
    }
    match find_app(&wanted) {
        Some((label, launch)) => {
            launch();
            (format!("{label} opened"), true)
        }
        None => {
            // Fork: Parakeet may have misheard the name ("Breath" for "Brave"):
            // the closest installed apps, for Claude to open the one meant.
            let close = similar_apps(&wanted);
            if close.is_empty() {
                (format!("No app named {name} on this computer."), false)
            } else {
                let list = close.join(", ");
                (format!("No app named {name}. The closest installed apps: {list}. The name may have been misheard: if one of them is clearly what the user meant, open it; otherwise ask."), false)
            }
        }
    }
}

/// Fork: edits needed to turn one name into the other (Levenshtein).
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}

/// Fork: installed apps whose name, or its first word, is within a few edits of
/// `wanted` (already normalized), closest first, five at most.
fn similar_apps(wanted: &str) -> Vec<String> {
    let limit = (wanted.chars().count() / 2).max(2);
    let mut found: Vec<(usize, String)> = Vec::new();
    for label in app_labels() {
        let norm = wake::normalize(&label);
        let first = norm.split(' ').next().unwrap_or("").to_string();
        let d = edit_distance(wanted, &norm).min(edit_distance(wanted, &first));
        if d <= limit && !found.iter().any(|(_, l)| *l == label) {
            found.push((d, label));
        }
    }
    found.sort();
    found.into_iter().take(5).map(|(_, l)| l).collect()
}

/// The Start menu's app names.
#[cfg(windows)]
fn app_labels() -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<std::path::PathBuf> = ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(|v| std::env::var_os(v))
        .map(|p| std::path::PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"))
        .collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                out.push(path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// ponytail: no suggestions on Linux yet, its .desktop names would need parsing again.
#[cfg(not(windows))]
fn app_labels() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod app_tests {
    use super::{edit_distance, is_stop};

    #[test]
    fn a_misheard_app_name_is_a_few_edits_away() {
        assert_eq!(edit_distance("breath", "brave"), 3);
        assert_eq!(edit_distance("brave", "brave"), 0);
        assert_eq!(edit_distance("", "abc"), 3);
    }

    #[test]
    fn stop_words_only_stop_the_answer() {
        assert!(is_stop("Stop."));
        assert!(is_stop("shut up!"));
        assert!(!is_stop("what time is it"));
    }
}

#[cfg(windows)]
fn find_app(wanted: &str) -> Option<(String, Box<dyn FnOnce()>)> {
    let mut roots = Vec::new();
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(std::path::PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(p) = std::env::var_os("ProgramData") {
        roots.push(std::path::PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    let mut best: Option<(usize, std::path::PathBuf)> = None;
    let mut stack = roots;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                let stem = wake::normalize(&path.file_stem().unwrap_or_default().to_string_lossy());
                // Fork: score 3, the shortcut's name is the start of what was said
                // ("Brave" for "Brave Browser").
                let score = if stem == wanted {
                    0
                } else if stem.starts_with(wanted) {
                    1
                } else if stem.contains(wanted) {
                    2
                } else if stem.len() >= 3 && wanted.starts_with(&format!("{stem} ")) {
                    3
                } else {
                    continue;
                };
                if best.as_ref().is_none_or(|(s, p)| score < *s || (score == *s && path.as_os_str().len() < p.as_os_str().len())) {
                    best = Some((score, path));
                }
            }
        }
    }
    let (_, path) = best?;
    let label = path.file_stem()?.to_string_lossy().to_string();
    Some((label, Box::new(move || crate::platform::reveal_folder(&path.to_string_lossy()))))
}

#[cfg(target_os = "linux")]
fn find_app(wanted: &str) -> Option<(String, Box<dyn FnOnce()>)> {
    let mut dirs = vec![std::path::PathBuf::from("/usr/share/applications"), std::path::PathBuf::from("/var/lib/flatpak/exports/share/applications")];
    dirs.push(crate::platform::home_dir().join(".local/share/applications"));
    dirs.push(crate::platform::home_dir().join(".local/share/flatpak/exports/share/applications"));
    let mut best: Option<(usize, String, String)> = None;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            if text.lines().any(|l| l.trim() == "NoDisplay=true") {
                continue;
            }
            let Some(app_name) = text.lines().find_map(|l| l.strip_prefix("Name=")).map(str::trim) else { continue };
            let n = wake::normalize(app_name);
            let score = if n == wanted { 0 } else if n.starts_with(wanted) { 1 } else if n.contains(wanted) { 2 } else { continue };
            let id = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
            if best.as_ref().is_none_or(|(s, _, _)| score < *s) {
                best = Some((score, app_name.to_string(), id));
            }
        }
    }
    let (_, label, id) = best?;
    Some((label, Box::new(move || {
        let mut cmd = std::process::Command::new("gtk-launch");
        cmd.arg(&id);
        let _ = crate::platform::no_console(&mut cmd).spawn();
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn the_voice_is_picked_like_on_the_mac() {
        let voices: Vec<Value> = serde_json::from_str(r#"[
            {"voice_id":"a","labels":{"gender":"male","accent":"american","age":"middle aged"}},
            {"voice_id":"b","labels":{"gender":"male","accent":"british","age":"young"}},
            {"voice_id":"c","labels":{"gender":"female","accent":"american"}},
            {"voice_id":"d","labels":{"gender":"female","language":"fr"}}
        ]"#).unwrap();
        assert_eq!(pick_voice(&voices, "male").as_deref(), Some("b"));
        assert_eq!(pick_voice(&voices, "female").as_deref(), Some("c"));
        assert_eq!(pick_voice(&[], "female"), None);
    }
}

/// With the models downloaded: `COUCOU_TEST_WAKE_WAV=… cargo test -- --ignored wake_in`.
#[cfg(test)]
mod with_models {
    #[test]
    #[ignore]
    fn hears_the_wake_phrase_in_a_recording() {
        let path = std::env::var("COUCOU_TEST_WAKE_WAV").expect("COUCOU_TEST_WAKE_WAV");
        let bytes = std::fs::read(&path).unwrap();
        let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        let pcm: Vec<f32> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let mut r = crate::speech::audio::Resampler::new(rate);
        let mut samples = Vec::new();
        r.process(&pcm, &mut samples);
        let mut vad = super::wake::Vad::default();
        let mut heard = Vec::new();
        for chunk in samples.chunks(1600) {
            for segment in vad.feed(chunk) {
                let text = crate::speech::transcribe(&segment).expect("models").text;
                println!("segment {:.2} s: {text}", segment.len() as f32 / 16_000.0);
                heard.push(super::wake::after_wake(&text));
            }
        }
        println!("{heard:?}");
        assert!(heard.iter().any(|h| h.as_deref().is_some_and(|q| !q.is_empty())));
    }
}
