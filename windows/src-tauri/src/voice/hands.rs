// Fork: « OK Coucou »'s eyes and hands. A screenshot of the main screen for
// Claude to look at, then the mouse and keyboard to act on it, the way a person
// would. Coordinates are pixels of the last screenshot (scaled down like every
// Coucou screenshot), mapped back to the screen here.
// ponytail: main screen only; a second monitor needs a monitor pick in look().

use std::path::PathBuf;

/// The folder the screenshot lands in: Claude Code is allowed to read it.
pub fn screenshot_dir() -> PathBuf {
    std::env::temp_dir().join("coucou-voice")
}

pub fn screenshot_path() -> PathBuf {
    screenshot_dir().join("screen.png")
}

/// The last screenshot as an API image block, for the API key path.
pub fn image_block() -> Option<serde_json::Value> {
    use base64::Engine;
    let bytes = std::fs::read(screenshot_path()).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(serde_json::json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } }))
}

/// A key name ("ctrl", "enter", "t", "f5"…) as a Windows virtual key.
pub fn vk_of(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    Some(match n.as_str() {
        "ctrl" | "control" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "win" | "windows" | "super" | "meta" | "cmd" => 0x5B,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "playpause" => 0xB3,
        "mute" => 0xAD,
        "volumedown" => 0xAE,
        "volumeup" => 0xAF,
        _ if n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()) => n.to_ascii_uppercase().as_bytes()[0] as u16,
        _ if n.starts_with('f') => match n[1..].parse::<u16>() {
            Ok(k @ 1..=24) => 0x6F + k,
            _ => return None,
        },
        _ => return None,
    })
}

/// "ctrl+shift+t" as virtual keys, in the order they are pressed.
pub fn parse_keys(keys: &str) -> Result<Vec<u16>, String> {
    let vks = keys
        .split('+')
        .filter(|k| !k.trim().is_empty())
        .map(|k| vk_of(k).ok_or_else(|| format!("Unknown key \"{}\".", k.trim())))
        .collect::<Result<Vec<_>, _>>()?;
    if vks.is_empty() {
        return Err("No keys given.".into());
    }
    Ok(vks)
}

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SetCursorPos, SM_CXSCREEN, SM_CYSCREEN};

    /// Screen pixels per screenshot pixel, from the last look.
    static SCALE: Mutex<f64> = Mutex::new(1.0);

    pub fn look() -> Result<String, String> {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let path = super::screenshot_path();
        std::fs::create_dir_all(super::screenshot_dir()).map_err(|e| e.to_string())?;
        crate::roam::capture(0, 0, w, h, &path)?;
        let fit = (crate::roam::MAX_EDGE as f64 / w.max(h) as f64).min(1.0);
        let (sw, sh) = ((w as f64 * fit).round(), (h as f64 * fit).round());
        *SCALE.lock().unwrap() = 1.0 / fit;
        Ok(format!(
            "Screenshot of the main screen ({sw}x{sh} pixels) saved at {}. Look at it, then use its pixel coordinates to click.",
            path.display()
        ))
    }

    fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn key(vk: u16, unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err("Windows blocked the input (an app running as administrator may be in front).".into())
        }
    }

    fn move_to(x: f64, y: f64) -> Result<(), String> {
        let s = *SCALE.lock().unwrap();
        unsafe { SetCursorPos((x * s).round() as i32, (y * s).round() as i32) }.map_err(|e| format!("Could not move the mouse: {e}"))
    }

    pub fn click(x: f64, y: f64, right: bool, double: bool) -> Result<String, String> {
        move_to(x, y)?;
        let (down, up) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        let times = if double { 2 } else { 1 };
        let inputs: Vec<INPUT> = (0..times).flat_map(|_| [mouse(down, 0), mouse(up, 0)]).collect();
        send(&inputs)?;
        Ok(format!("{} at {x:.0},{y:.0}.", if double { "Double-clicked" } else if right { "Right-clicked" } else { "Clicked" }))
    }

    pub fn type_text(text: &str) -> Result<String, String> {
        let mut inputs = Vec::new();
        for unit in text.encode_utf16() {
            if unit == u16::from(b'\n') {
                inputs.push(key(0x0D, 0, KEYBD_EVENT_FLAGS(0)));
                inputs.push(key(0x0D, 0, KEYEVENTF_KEYUP));
            } else {
                inputs.push(key(0, unit, KEYEVENTF_UNICODE));
                inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        send(&inputs)?;
        Ok(format!("Typed {} characters.", text.chars().count()))
    }

    pub fn press_keys(keys: &str) -> Result<String, String> {
        let vks = super::parse_keys(keys)?;
        let mut inputs: Vec<INPUT> = vks.iter().map(|&v| key(v, 0, KEYBD_EVENT_FLAGS(0))).collect();
        inputs.extend(vks.iter().rev().map(|&v| key(v, 0, KEYEVENTF_KEYUP)));
        send(&inputs)?;
        Ok(format!("Pressed {keys}."))
    }

    pub fn scroll(at: Option<(f64, f64)>, down: bool, amount: i32) -> Result<String, String> {
        if let Some((x, y)) = at {
            move_to(x, y)?;
        }
        let clicks = amount.clamp(1, 30);
        send(&[mouse(MOUSEEVENTF_WHEEL, 120 * clicks * if down { -1 } else { 1 })])?;
        Ok(format!("Scrolled {} {clicks}.", if down { "down" } else { "up" }))
    }
}

#[cfg(not(windows))]
mod imp {
    const ONLY_WINDOWS: &str = "Seeing and controlling the screen only works on Windows for now.";
    pub fn look() -> Result<String, String> {
        Err(ONLY_WINDOWS.into())
    }
    pub fn click(_: f64, _: f64, _: bool, _: bool) -> Result<String, String> {
        Err(ONLY_WINDOWS.into())
    }
    pub fn type_text(_: &str) -> Result<String, String> {
        Err(ONLY_WINDOWS.into())
    }
    pub fn press_keys(_: &str) -> Result<String, String> {
        Err(ONLY_WINDOWS.into())
    }
    pub fn scroll(_: Option<(f64, f64)>, _: bool, _: i32) -> Result<String, String> {
        Err(ONLY_WINDOWS.into())
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_become_virtual_keys() {
        assert_eq!(parse_keys("ctrl+shift+t").unwrap(), vec![0x11, 0x10, 0x54]);
        assert_eq!(parse_keys("Enter").unwrap(), vec![0x0D]);
        assert_eq!(parse_keys("alt+f4").unwrap(), vec![0x12, 0x73]);
        assert_eq!(parse_keys("f").unwrap(), vec![0x46]);
        assert_eq!(parse_keys("win+5").unwrap(), vec![0x5B, 0x35]);
        assert!(parse_keys("ctrl+banana").is_err());
        assert!(parse_keys("").is_err());
    }
}
