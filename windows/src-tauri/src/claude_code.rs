// The Claude Code relay: with no Anthropic API key saved, the chat, Flow's
// clean-up and the notes of a call are answered by the user's own Claude Code
// (`claude -p`), signed in with their own account. Coucou reads no credential
// and makes no network call of its own: Claude Code answers exactly as it does
// in a terminal.
//
// Each run is kept apart from the user's sessions: no settings file is loaded
// (so no hooks: Coucou's own would show the relay's runs as sessions), no MCP
// server, no skill, nothing saved to resume, and it runs in an empty folder of
// Coucou's, so no CLAUDE.md is picked up. It may only use the tools it is
// given: web search for the chat, and reading the one dropped file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use crate::chat::{self, ChatContext, ModelInfo};
use crate::i18n::{t, tf};
use crate::{platform, settings};

/// The models offered in the picker without a key. Claude Code takes these ids
/// as they are, and so does the API once a key is added.
const MODELS: [(&str, &str); 3] = [
    ("claude-opus-5", "Claude Opus 5"),
    ("claude-sonnet-5", "Claude Sonnet 5"),
    ("claude-haiku-4-5", "Claude Haiku 4.5"),
];

/// What one run of `claude -p` is asked.
pub struct Request<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub prompt: &'a str,
    /// Built-in tools the run may use; none at all when empty.
    pub tools: &'a [&'a str],
    /// A folder the run may read from, besides its own.
    pub read_dir: Option<&'a Path>,
    /// Fork: « OK Coucou »'s Full access. Every Claude Code tool (shell, files,
    /// web) with no permission prompt, the user's folder added; `tools` is unused.
    pub full_access: bool,
    pub timeout: Duration,
}

/// The Claude Code CLI, when it is installed. npm's `claude.cmd` only starts the
/// native `claude.exe` it installed next to it: that is run instead, because a
/// batch file can't be given a multi-line argument such as a system prompt
/// (Rust refuses it: "batch file arguments are invalid").
pub fn exe() -> Option<PathBuf> {
    let found = platform::cli_candidates("claude").into_iter().next()?;
    if found.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
        let native = found
            .with_file_name("node_modules")
            .join("@anthropic-ai")
            .join("claude-code")
            .join("bin")
            .join("claude.exe");
        if native.is_file() {
            return Some(native);
        }
    }
    Some(found)
}

pub fn available() -> bool {
    exe().is_some()
}

/// The models offered in the picker when Claude Code answers.
pub fn models() -> Vec<ModelInfo> {
    MODELS.iter().map(|(id, label)| ModelInfo { id: (*id).into(), label: (*label).into() }).collect()
}

/// Runs `claude -p` once and returns the text of its answer, or why there is none.
pub async fn ask(request: &Request<'_>) -> Result<String, String> {
    let exe = exe().ok_or_else(|| t("Claude Code is not installed."))?;
    let workdir = settings::local_dir().join("relay");
    std::fs::create_dir_all(&workdir).map_err(|e| e.to_string())?;

    let mut cmd = tokio::process::Command::new(&exe);
    cmd.args(args(request))
        .current_dir(&workdir)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = path_with(&exe) {
        cmd.env("PATH", path);
    }
    platform::no_console(cmd.as_std_mut());

    let mut child = cmd.spawn().map_err(|e| tf("Could not start Claude Code: {error}", &[("error", &e.to_string())]))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(request.prompt.as_bytes()).await.map_err(|e| e.to_string())?;
    }
    let output = tokio::time::timeout(request.timeout, child.wait_with_output())
        .await
        .map_err(|_| t("Claude Code took too long to answer."))?
        .map_err(|e| e.to_string())?;
    parse(&output.stdout).map_err(|err| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        match stderr.trim() {
            "" => err,
            detail => format!("{err} ({})", detail.lines().last().unwrap_or(detail)),
        }
    })
}

/// An npm install is a `#!/usr/bin/env node` script: its own folder first on
/// PATH so it finds its Node, as codex_plan.rs does for Codex.
fn path_with(exe: &Path) -> Option<OsString> {
    let mut dirs = vec![exe.parent()?.to_path_buf()];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(dirs).ok()
}

// ── Fork: « OK Coucou »'s warm Claude Code ───────────────────────────────────
// Starting `claude -p` costs about 5 s before the model sees anything; the model
// itself answers in about 1 s. So « OK Coucou » keeps one Claude Code open for a
// conversation (stream-json in and out): each step sends only what is new. A
// spare starts when the wake phrase is heard, while the user is still talking.

/// The warm session's own system prompt: Coucou's instructions come in its
/// first message, so a spare can start before they are known.
const LIVE_SYSTEM: &str = "You are the brain of Coucou's voice assistant. Follow the instructions in <instructions> \
in the first message exactly, for the whole conversation.";

struct Live {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<String>,
    key: Vec<OsString>,
    /// The conversation it has answered; the next message continues it.
    seen: Option<Vec<Value>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Live {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn ask(&mut self, text: &str, timeout: Duration) -> Result<String, String> {
        use std::io::Write;
        use std::sync::mpsc::RecvTimeoutError;
        let line = serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } });
        writeln!(self.stdin, "{line}")
            .and_then(|_| self.stdin.flush())
            .map_err(|e| tf("Could not start Claude Code: {error}", &[("error", &e.to_string())]))?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.lines.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(l) if serde_json::from_str::<Value>(&l).is_ok_and(|v| v["type"] == "result") => return parse(l.as_bytes()),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Err(t("Claude Code took too long to answer.")),
                Err(RecvTimeoutError::Disconnected) => return Err(t("Claude Code gave no answer.")),
            }
        }
    }
}

static SPARE: std::sync::Mutex<Option<Live>> = std::sync::Mutex::new(None);
static SESSION: std::sync::Mutex<Option<Live>> = std::sync::Mutex::new(None);

/// The arguments of a warm session; two sessions with the same ones are interchangeable.
pub fn live_args(model: &str, tools: &[&str], read_dir: Option<&Path>, full_access: bool) -> Vec<OsString> {
    let request = Request { model, system: LIVE_SYSTEM, prompt: "", tools, read_dir, full_access, timeout: Duration::ZERO };
    let mut out = args(&request);
    out[2] = "stream-json".into(); // args() starts with -p --output-format json
    for a in ["--input-format", "stream-json", "--verbose", "--effort", "low"] {
        out.push(a.into());
    }
    out
}

fn start(key: Vec<OsString>) -> Result<Live, String> {
    use std::io::BufRead;
    let exe = exe().ok_or_else(|| t("Claude Code is not installed."))?;
    let workdir = settings::local_dir().join("relay");
    std::fs::create_dir_all(&workdir).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(&key)
        .current_dir(&workdir)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = path_with(&exe) {
        cmd.env("PATH", path);
    }
    platform::no_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| tf("Could not start Claude Code: {error}", &[("error", &e.to_string())]))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(t("Claude Code gave no answer."));
    };
    let (tx, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Ok(Live { child, stdin, lines, key, seen: None })
}

/// Starts a spare Claude Code, unless one with these arguments is already waiting.
pub fn prewarm(key: Vec<OsString>) {
    let mut spare = SPARE.lock().unwrap();
    if spare.as_mut().is_some_and(|s| s.key == key && s.alive()) {
        return;
    }
    match start(key) {
        Ok(live) => *spare = Some(live),
        Err(err) => crate::log::line(format!("voice: no warm Claude Code: {err}")),
    }
}

/// One step of a conversation in the warm session. When `messages` continues
/// what it answered (its own reply, then more), only the new part is sent;
/// otherwise a spare (or a new Claude Code) gets the instructions and all of it.
pub fn converse(
    key: Vec<OsString>,
    instructions: &str,
    messages: &[Value],
    render: impl Fn(&[Value]) -> String,
    timeout: Duration,
) -> Result<String, String> {
    let mut session = SESSION.lock().unwrap();
    let continued = session.as_mut().and_then(|s| {
        let seen = s.seen.as_ref()?.len();
        let same = s.key == key && messages.len() > seen + 1 && s.seen.as_deref() == Some(&messages[..seen]);
        (same && s.alive()).then_some(seen)
    });
    let text = match continued {
        Some(seen) => render(&messages[seen + 1..]),
        None => {
            let spare = SPARE.lock().unwrap().take().filter(|s| s.key == key).and_then(|mut s| s.alive().then_some(s));
            *session = Some(match spare {
                Some(live) => live,
                None => start(key)?,
            });
            format!("<instructions>\n{instructions}\n</instructions>\n\n{}", render(messages))
        }
    };
    let result = match session.as_mut() {
        Some(live) => live.ask(&text, timeout),
        None => Err(t("Claude Code gave no answer.")),
    };
    if result.is_ok() {
        if let Some(live) = session.as_mut() {
            live.seen = Some(messages.to_vec());
        }
    } else {
        *session = None;
    }
    result
}

fn args(request: &Request<'_>) -> Vec<OsString> {
    let mut out: Vec<OsString> = [
        "-p",
        "--output-format",
        "json",
        "--model",
        request.model,
        "--system-prompt",
        request.system,
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if request.full_access {
        out.push("--dangerously-skip-permissions".into());
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            out.push("--add-dir".into());
            out.push(home);
        }
    } else {
        out.push("--tools".into());
        out.push(request.tools.join(",").into());
        if !request.tools.is_empty() {
            out.push("--allowedTools".into());
            out.push(request.tools.join(",").into());
        }
    }
    if let Some(dir) = request.read_dir {
        out.push("--add-dir".into());
        out.push(dir.as_os_str().to_owned());
    }
    for flag in ["--setting-sources", "", "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
        out.push(flag.into());
    }
    out
}

/// The answer's text from `claude -p --output-format json`.
fn parse(stdout: &[u8]) -> Result<String, String> {
    let json: Value = serde_json::from_slice(stdout).map_err(|_| t("Claude Code gave no answer."))?;
    let result = json.get("result").and_then(Value::as_str).unwrap_or("").trim();
    if json.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
        let why = if result.is_empty() { t("Claude Code could not answer.") } else { result.to_string() };
        return Err(why);
    }
    if result.is_empty() {
        return Err(t("No response text."));
    }
    Ok(result.to_string())
}

/// One chat turn as a single prompt: the earlier plain turns, the context the
/// first question carries, then the question.
pub fn chat_prompt(history: &[Value], first: bool, context: Option<&ChatContext>, query: &str) -> String {
    let mut out = String::new();
    if !history.is_empty() {
        out.push_str("The conversation so far:\n<conversation>\n");
        for turn in history {
            let role = turn.get("role").and_then(Value::as_str).unwrap_or("user");
            let text = turn.get("content").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("<{role}>\n{text}\n</{role}>\n"));
        }
        out.push_str("</conversation>\n\nThe user's new message:\n");
    }
    match context.filter(|_| first) {
        Some(ChatContext::File { name, path }) => {
            out.push_str(&format!("File: {name} (read it at {path})\n\n"));
        }
        Some(ChatContext::Window { app_name, title, url }) => {
            out.push_str(&chat::window_line(app_name, title, url.as_deref()));
            out.push_str("\n\n");
        }
        None => {}
    }
    out.push_str(query);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_run_loads_no_settings_and_only_the_tools_it_is_given() {
        let request = Request {
            model: "claude-x",
            system: "sys",
            prompt: "hi",
            tools: &[],
            read_dir: None,
            full_access: false,
            timeout: Duration::from_secs(1),
        };
        let a = strings(&args(&request));
        assert_eq!(&a[..8], ["-p", "--output-format", "json", "--model", "claude-x", "--system-prompt", "sys", "--tools"]);
        assert_eq!(a[8], "");
        assert!(!a.contains(&"--allowedTools".to_string()));
        assert!(!a.contains(&"--add-dir".to_string()));
        let sources = a.iter().position(|x| x == "--setting-sources").unwrap();
        assert_eq!(a[sources + 1], "");
        for flag in ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
            assert!(a.contains(&flag.to_string()), "{flag}");
        }

        let inbox = PathBuf::from("/tmp/inbox");
        let request = Request { tools: &["WebSearch", "Read"], read_dir: Some(&inbox), ..request };
        let a = strings(&args(&request));
        assert_eq!(a[8], "WebSearch,Read");
        let allowed = a.iter().position(|x| x == "--allowedTools").unwrap();
        assert_eq!(a[allowed + 1], "WebSearch,Read");
        let dir = a.iter().position(|x| x == "--add-dir").unwrap();
        assert_eq!(a[dir + 1], "/tmp/inbox");
    }

    #[test]
    fn the_answer_or_the_error_comes_from_the_result_field() {
        assert_eq!(parse(br#"{"type":"result","is_error":false,"result":" Hi "}"#).unwrap(), "Hi");
        assert_eq!(parse(br#"{"is_error":true,"result":"Not logged in"}"#).unwrap_err(), "Not logged in");
        assert_eq!(parse(br#"{"is_error":true}"#).unwrap_err(), "Claude Code could not answer.");
        assert_eq!(parse(br#"{"is_error":false,"result":"  "}"#).unwrap_err(), "No response text.");
        assert_eq!(parse(b"[claude-code:unrecognized_model]").unwrap_err(), "Claude Code gave no answer.");
    }

    #[test]
    fn the_prompt_carries_the_history_then_the_context_then_the_question() {
        assert_eq!(chat_prompt(&[], true, None, "q"), "q");
        let history = vec![json!({"role":"user","content":"a"}), json!({"role":"assistant","content":"b"})];
        let p = chat_prompt(&history, false, None, "c");
        assert_eq!(
            p,
            "The conversation so far:\n<conversation>\n<user>\na\n</user>\n<assistant>\nb\n</assistant>\n</conversation>\n\nThe user's new message:\nc"
        );
        let file = ChatContext::File { name: "a.pdf".into(), path: "/inbox/a.pdf".into() };
        assert_eq!(chat_prompt(&[], true, Some(&file), "why?"), "File: a.pdf (read it at /inbox/a.pdf)\n\nwhy?");
        assert!(chat_prompt(&history, false, Some(&file), "why?").ends_with("message:\nwhy?"));
        let win = ChatContext::Window { app_name: "Code".into(), title: "main.rs".into(), url: None };
        assert_eq!(chat_prompt(&[], true, Some(&win), "q"), "Context — App: Code, Window: main.rs\n\nq");
    }

    #[test]
    fn a_warm_session_streams_json_both_ways() {
        let a = strings(&live_args("claude-x", &["WebSearch"], None, false));
        assert_eq!(&a[..3], ["-p", "--output-format", "stream-json"]);
        let input = a.iter().position(|x| x == "--input-format").unwrap();
        assert_eq!(a[input + 1], "stream-json");
        assert!(a.contains(&"--verbose".to_string()));
        let sys = a.iter().position(|x| x == "--system-prompt").unwrap();
        assert_eq!(a[sys + 1], LIVE_SYSTEM);
    }

    #[test]
    fn the_picker_offers_the_same_models_as_the_settings() {
        let ids: Vec<String> = models().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["claude-opus-5", "claude-sonnet-5", "claude-haiku-4-5"]);
    }
}

#[cfg(test)]
mod full_access_tests {
    use super::*;

    #[test]
    fn full_access_skips_the_permission_prompts_and_the_tool_list() {
        let request = Request {
            model: "claude-x",
            system: "sys",
            prompt: "hi",
            tools: &["WebSearch"],
            read_dir: None,
            full_access: true,
            timeout: Duration::from_secs(1),
        };
        let a: Vec<String> = args(&request).iter().map(|x| x.to_string_lossy().into_owned()).collect();
        assert!(a.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(!a.contains(&"--tools".to_string()));
        assert!(!a.contains(&"--allowedTools".to_string()));
    }
}
