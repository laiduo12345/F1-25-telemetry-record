//! Zero-dependency Push-to-Talk (PTT) input listener for Keyboard, Mouse Side Buttons,
//! XInput Gamepads, and WinMM DirectInput/HID Steering Wheels & Joysticks.
//!
//! Supported binding strings persisted in `AddonConfig::voice_ptt_binding`:
//! - `vk:<hex>` — Windows Virtual Key (e.g. `vk:0x56` = `V`, `vk:0x05` = Mouse Side 1 / X1, `vk:0x14` = CapsLock)
//! - `xinput:<pad_0..3>:<mask_hex>` — Xbox / XInput controller button (e.g. `xinput:0:0x0100` = Pad #1 LB)
//! - `joy:<joy_0..15>:btn:<btn_0..31>` — Steering wheel / joystick / button box via `winmm.dll::joyGetPosEx`

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::{SttProvider, VoiceTriggerMode};
use crate::radio_service::{submit_radio_audio_question, submit_radio_question};
use crate::state::AppState;
use crate::voice_io::{
    start_mic_recording, stop_mic_and_transcribe_detailed, stop_mic_capture_wav,
};

/// Tail buffer kept after releasing the PTT button so the final syllable isn't clipped.
const PTT_RELEASE_TAIL_MS: u64 = 220;
/// Maximum single PTT hold duration to guard against a stuck key/button.
const PTT_MAX_HOLD_SECS: u64 = 30;

/// Parsed Push-to-Talk input binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PttBinding {
    VirtualKey(u16),
    XInputButton { pad: u8, mask: u16 },
    JoystickButton { joy_id: u32, button_index: u8 },
}

impl PttBinding {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        if let Some(hex) = lower.strip_prefix("vk:") {
            let hex = hex.trim_start_matches("0x");
            let vk = u16::from_str_radix(hex, 16).ok()?;
            if (0x04..=0xFE).contains(&vk) {
                return Some(Self::VirtualKey(vk));
            }
            return None;
        }
        if let Some(rest) = lower.strip_prefix("xinput:") {
            let (pad_s, mask_s) = rest.split_once(':')?;
            let pad: u8 = pad_s.parse().ok()?;
            let mask_hex = mask_s.trim_start_matches("0x");
            let mask = u16::from_str_radix(mask_hex, 16).ok()?;
            if pad < 4 && mask != 0 {
                return Some(Self::XInputButton { pad, mask });
            }
            return None;
        }
        if let Some(rest) = lower.strip_prefix("joy:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() == 3 && parts[1] == "btn" {
                let joy_id: u32 = parts[0].parse().ok()?;
                let button_index: u8 = parts[2].parse().ok()?;
                if joy_id < 16 && button_index < 32 {
                    return Some(Self::JoystickButton {
                        joy_id,
                        button_index,
                    });
                }
            }
            return None;
        }
        // Friendly single-letter shorthand (e.g. "V" or "B") -> ASCII Virtual Key.
        if s.len() == 1 {
            let b = s.as_bytes()[0].to_ascii_uppercase();
            if b.is_ascii_alphanumeric() {
                return Some(Self::VirtualKey(u16::from(b)));
            }
        }
        None
    }

    pub fn to_config_string(&self) -> String {
        match self {
            Self::VirtualKey(vk) => format!("vk:0x{vk:02X}"),
            Self::XInputButton { pad, mask } => format!("xinput:{pad}:0x{mask:04X}"),
            Self::JoystickButton {
                joy_id,
                button_index,
            } => format!("joy:{joy_id}:btn:{button_index}"),
        }
    }

    pub fn display_label(&self, zh: bool) -> String {
        match self {
            Self::VirtualKey(vk) => {
                let name = vk_name(*vk, zh);
                if zh {
                    format!("键鼠 {name} (vk:0x{vk:02X})")
                } else {
                    format!("Key/Mouse {name} (vk:0x{vk:02X})")
                }
            }
            Self::XInputButton { pad, mask } => {
                let btn = xinput_mask_name(*mask);
                if zh {
                    format!("Xbox 手柄 #{} {btn}", pad + 1)
                } else {
                    format!("Gamepad #{} {btn}", pad + 1)
                }
            }
            Self::JoystickButton {
                joy_id,
                button_index,
            } => {
                if zh {
                    format!("方向盘/外设 #{} 按键 {}", joy_id + 1, button_index + 1)
                } else {
                    format!("Wheel/Stick #{} Button {}", joy_id + 1, button_index + 1)
                }
            }
        }
    }
}

/// Format a raw config binding string for UI display.
pub fn format_ptt_binding_label(raw: &str, zh: bool) -> String {
    match PttBinding::parse(raw) {
        Some(b) => b.display_label(zh),
        None if raw.trim().is_empty() => {
            if zh {
                "未绑定（点击下方按钮录制按键）".to_string()
            } else {
                "Not bound (click Bind PTT Button below)".to_string()
            }
        }
        None => {
            if zh {
                format!("无效绑定: {}", raw.trim())
            } else {
                format!("Invalid binding: {}", raw.trim())
            }
        }
    }
}

fn vk_name(vk: u16, zh: bool) -> String {
    match vk {
        0x04 => if zh { "鼠标中键" } else { "Middle Mouse" }.to_string(),
        0x05 => if zh {
            "鼠标侧键 1 (X1)"
        } else {
            "Mouse Side 1 (X1)"
        }
        .to_string(),
        0x06 => if zh {
            "鼠标侧键 2 (X2)"
        } else {
            "Mouse Side 2 (X2)"
        }
        .to_string(),
        0x09 => "Tab".to_string(),
        0x14 => "CapsLock".to_string(),
        0x20 => if zh { "空格 Space" } else { "Space" }.to_string(),
        0xA0 => "Left Shift".to_string(),
        0xA1 => "Right Shift".to_string(),
        0xA2 => "Left Ctrl".to_string(),
        0xA3 => "Right Ctrl".to_string(),
        0xA4 => "Left Alt".to_string(),
        0xA5 => "Right Alt".to_string(),
        0xC0 => "` (~)".to_string(),
        0x30..=0x39 | 0x41..=0x5A => format!("{}", (vk as u8) as char),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        other => format!("0x{other:02X}"),
    }
}

fn xinput_mask_name(mask: u16) -> String {
    match mask {
        0x0001 => "DPad Up".to_string(),
        0x0002 => "DPad Down".to_string(),
        0x0004 => "DPad Left".to_string(),
        0x0008 => "DPad Right".to_string(),
        0x0010 => "Start".to_string(),
        0x0020 => "Back".to_string(),
        0x0040 => "LS Click".to_string(),
        0x0080 => "RS Click".to_string(),
        0x0100 => "LB".to_string(),
        0x0200 => "RB".to_string(),
        0x1000 => "A".to_string(),
        0x2000 => "B".to_string(),
        0x4000 => "X".to_string(),
        0x8000 => "Y".to_string(),
        other => format!("0x{other:04X}"),
    }
}

/// Check whether `binding` is currently pressed (Windows native; always `false` on non-Windows).
pub fn is_binding_pressed(binding: &PttBinding) -> bool {
    #[cfg(windows)]
    {
        win_input::is_binding_pressed(binding)
    }
    #[cfg(not(windows))]
    {
        let _ = binding;
        false
    }
}

/// Wait up to `timeout` for a fresh press of any Keyboard key, Mouse side button, XInput gamepad button,
/// or Steering Wheel / Joystick button (ignoring buttons already held when capture started).
pub fn capture_next_binding(timeout: Duration) -> Result<PttBinding, String> {
    #[cfg(windows)]
    {
        win_input::capture_next_binding(timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = timeout;
        Err("Interactive PTT key/wheel capture is only supported on Windows.".to_string())
    }
}

/// Background Push-to-Talk monitor worker started by the Swofty helper binary.
pub struct PttWorker {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl PttWorker {
    pub fn start(state: Arc<Mutex<AppState>>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("f1-ptt-monitor".to_string())
            .spawn(move || run_ptt_loop(state, stop_bg))
            .ok();
        Self { stop, handle }
    }

    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PttWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run_ptt_loop(state: Arc<Mutex<AppState>>, stop: Arc<AtomicBool>) {
    let mut holding = false;
    let mut hold_started = Instant::now();
    let mut active_binding: Option<PttBinding> = None;
    // A held key at startup, after capture, or at the 30s cutoff is not a new press.
    let mut armed = false;
    let mut dispatch: Option<JoinHandle<()>> = None;

    while !stop.load(Ordering::Relaxed) {
        let (mode, raw_binding, capturing_bind, cache_dir, is_zh) = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            (
                guard.config.voice_trigger_mode,
                guard.config.voice_ptt_binding.clone(),
                guard.radio_hub.ptt_bind_capturing,
                guard.cache_dir.clone(),
                guard.config.engineer_language != "en",
            )
        };

        let parsed = PttBinding::parse(&raw_binding);
        if mode != VoiceTriggerMode::PushToTalk || capturing_bind || parsed != active_binding {
            if holding {
                holding = false;
                // Never leave the microphone running when the binding changes.
                let _ = stop_mic_capture_wav(&cache_dir);
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.radio_hub.mic_listening = false;
                guard.bump_ui_version();
            }
            active_binding = parsed;
            armed = false;
            if mode != VoiceTriggerMode::PushToTalk || capturing_bind {
                thread::sleep(Duration::from_millis(150));
                continue;
            }
        }
        let Some(ref binding) = active_binding else {
            thread::sleep(Duration::from_millis(150));
            continue;
        };

        let pressed = is_binding_pressed(binding);
        if !pressed {
            armed = true;
        }
        if pressed && !holding && armed {
            armed = false;
            // The previous STT worker may still be reading voice_capture.wav.
            if dispatch.as_ref().is_some_and(|job| !job.is_finished()) {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.radio_hub.last_stt_error = Some(if is_zh {
                    "上一条语音仍在识别，请松开后重试。".into()
                } else {
                    "Transcription in progress. Release and try again.".into()
                });
                continue;
            }
            match start_mic_recording(&cache_dir) {
                Ok(()) => {
                    holding = true;
                    hold_started = Instant::now();
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.radio_hub.mic_listening = true;
                    guard.radio_hub.last_stt_error = None;
                    guard.radio_hub.last_mic_status = Some(if is_zh {
                        format!("长按录音中 ({}) — 松手即发…", binding.display_label(true))
                    } else {
                        format!(
                            "PTT Holding ({}) — release to send…",
                            binding.display_label(false)
                        )
                    });
                    guard.bump_ui_version();
                }
                Err(err) => {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.radio_hub.mic_listening = false;
                    guard.radio_hub.last_stt_error = Some(err);
                    guard.bump_ui_version();
                    drop(guard);
                    thread::sleep(Duration::from_millis(500));
                }
            }
        } else if holding
            && (!pressed || hold_started.elapsed() >= Duration::from_secs(PTT_MAX_HOLD_SECS))
        {
            holding = false;
            // Brief tail buffer so the last syllable is never clipped on release.
            thread::sleep(Duration::from_millis(PTT_RELEASE_TAIL_MS));
            let cfg = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.radio_hub.mic_listening = false;
                guard.radio_hub.last_mic_status = Some(if is_zh {
                    "松手，正在识别并发送…".to_string()
                } else {
                    "Released — transcribing & sending…".to_string()
                });
                guard.bump_ui_version();
                guard.config.clone()
            };

            let st = Arc::clone(&state);
            let cdir = cache_dir.clone();
            dispatch = thread::Builder::new()
                .name("f1-ptt-dispatch".to_string())
                .spawn(move || {
                    if cfg.stt_provider == SttProvider::NativeMultimodalAudio {
                        match stop_mic_capture_wav(&cdir) {
                            Ok(clip) => {
                                if !clip.is_speech_like {
                                    let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.radio_hub.last_mic_status = Some(clip.capture_summary);
                                    guard.radio_hub.last_stt_error = Some(
                                        "PTT clip too quiet/short — skipped sending.".to_string(),
                                    );
                                    guard.bump_ui_version();
                                } else {
                                    let summary = clip.capture_summary.clone();
                                    match submit_radio_audio_question(
                                        &st,
                                        "voice:ptt",
                                        clip.wav_bytes,
                                        summary.clone(),
                                    ) {
                                        Ok(_) => {
                                            let mut guard =
                                                st.lock().unwrap_or_else(|e| e.into_inner());
                                            guard.radio_hub.last_mic_status = Some(summary);
                                            guard.radio_hub.last_stt_error = None;
                                            guard.bump_ui_version();
                                        }
                                        Err(err) => {
                                            let mut guard =
                                                st.lock().unwrap_or_else(|e| e.into_inner());
                                            guard.radio_hub.last_mic_status = Some(summary);
                                            guard.radio_hub.last_stt_error = Some(err);
                                            guard.bump_ui_version();
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
                                guard.radio_hub.last_stt_error = Some(err);
                                guard.bump_ui_version();
                            }
                        }
                    } else {
                        match stop_mic_and_transcribe_detailed(&cfg, &cdir) {
                            Ok(res) => {
                                if res.heard_text.trim().is_empty() {
                                    let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.radio_hub.last_mic_status = Some(res.capture_summary);
                                    guard.radio_hub.last_heard_text = Some(String::new());
                                    guard.radio_hub.last_stt_error = Some(format!(
                                        "STT ({}) returned empty text (no speech recognized).",
                                        cfg.stt_provider.as_str()
                                    ));
                                    guard.bump_ui_version();
                                } else {
                                    {
                                        let mut guard =
                                            st.lock().unwrap_or_else(|e| e.into_inner());
                                        guard.radio_hub.last_mic_status = Some(res.capture_summary);
                                        guard.radio_hub.last_heard_text =
                                            Some(res.heard_text.clone());
                                        guard.radio_hub.last_stt_error = None;
                                        guard.bump_ui_version();
                                    }
                                    let _ = submit_radio_question(&st, "voice:ptt", res.heard_text);
                                }
                            }
                            Err(err) => {
                                let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
                                guard.radio_hub.last_stt_error = Some(err);
                                guard.bump_ui_version();
                            }
                        }
                    }
                })
                .ok();
            if dispatch.is_none() {
                let _ = stop_mic_capture_wav(&cache_dir);
                let mut app = state.lock().unwrap_or_else(|e| e.into_inner());
                app.radio_hub.last_stt_error = Some("Cannot start speech worker".into());
            }
        }

        thread::sleep(Duration::from_millis(20));
    }
    if holding {
        let cache = state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cache_dir
            .clone();
        let _ = stop_mic_capture_wav(&cache);
    }
}

#[cfg(windows)]
mod win_input {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::PttBinding;

    const JOY_RETURNBUTTONS: u32 = 0x0000_0080;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JoyInfoEx {
        dw_size: u32,
        dw_flags: u32,
        dw_x_pos: u32,
        dw_y_pos: u32,
        dw_z_pos: u32,
        dw_r_pos: u32,
        dw_u_pos: u32,
        dw_v_pos: u32,
        dw_buttons: u32,
        dw_button_number: u32,
        dw_pov: u32,
        dw_reserved1: u32,
        dw_reserved2: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputGamepad {
        w_buttons: u16,
        b_left_trigger: u8,
        b_right_trigger: u8,
        s_thumb_lx: i16,
        s_thumb_ly: i16,
        s_thumb_rx: i16,
        s_thumb_ry: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct XInputState {
        dw_packet_number: u32,
        gamepad: XInputGamepad,
    }

    type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn joyGetPosEx(u_joy_id: u32, pji: *mut JoyInfoEx) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const i8) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const i8) -> *mut c_void;
    }

    fn resolve_xinput_get_state() -> Option<XInputGetStateFn> {
        static FN: OnceLock<Option<XInputGetStateFn>> = OnceLock::new();
        *FN.get_or_init(|| {
            for dll in [c"xinput1_4.dll", c"xinput1_3.dll", c"xinput9_1_0.dll"] {
                let h = unsafe { LoadLibraryA(dll.as_ptr()) };
                if !h.is_null() {
                    let sym = unsafe { GetProcAddress(h, c"XInputGetState".as_ptr()) };
                    if !sym.is_null() {
                        let f: XInputGetStateFn = unsafe { std::mem::transmute(sym) };
                        return Some(f);
                    }
                }
            }
            None
        })
    }

    fn poll_vk(vk: u16) -> bool {
        let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
        (state as u16 & 0x8000) != 0
    }

    fn poll_xinput_buttons(pad: u8) -> u16 {
        let Some(f) = resolve_xinput_get_state() else {
            return 0;
        };
        let mut st = XInputState::default();
        let rc = unsafe { f(u32::from(pad), &mut st) };
        if rc == 0 { st.gamepad.w_buttons } else { 0 }
    }

    fn poll_joy_buttons(joy_id: u32) -> u32 {
        let mut info = JoyInfoEx {
            dw_size: std::mem::size_of::<JoyInfoEx>() as u32,
            dw_flags: JOY_RETURNBUTTONS,
            dw_x_pos: 0,
            dw_y_pos: 0,
            dw_z_pos: 0,
            dw_r_pos: 0,
            dw_u_pos: 0,
            dw_v_pos: 0,
            dw_buttons: 0,
            dw_button_number: 0,
            dw_pov: 0,
            dw_reserved1: 0,
            dw_reserved2: 0,
        };
        let rc = unsafe { joyGetPosEx(joy_id, &mut info) };
        if rc == 0 { info.dw_buttons } else { 0 }
    }

    pub fn is_binding_pressed(binding: &PttBinding) -> bool {
        match binding {
            PttBinding::VirtualKey(vk) => poll_vk(*vk),
            PttBinding::XInputButton { pad, mask } => (poll_xinput_buttons(*pad) & *mask) != 0,
            PttBinding::JoystickButton {
                joy_id,
                button_index,
            } => (poll_joy_buttons(*joy_id) & (1u32 << *button_index)) != 0,
        }
    }

    fn is_bindable_vk(vk: u16) -> bool {
        // Exclude left/right click (0x01, 0x02), generic Shift/Ctrl/Alt (0x10..=0x12 — use specific L/R 0xA0..=0xA5),
        // Escape (0x1B), Win keys (0x5B, 0x5C).
        if !(0x04..=0xFE).contains(&vk) {
            return false;
        }
        !matches!(vk, 0x07 | 0x10..=0x12 | 0x1B | 0x5B | 0x5C)
    }

    pub fn capture_next_binding(timeout: Duration) -> Result<PttBinding, String> {
        // Snapshot baseline held keys/buttons so resting sim-rig toggles or the UI click itself are ignored.
        let mut base_vk = [false; 256];
        for vk in 0x04..=0xFEu16 {
            if is_bindable_vk(vk) {
                base_vk[vk as usize] = poll_vk(vk);
            }
        }
        let mut base_xinput = [0u16; 4];
        for (pad, slot) in base_xinput.iter_mut().enumerate() {
            *slot = poll_xinput_buttons(pad as u8);
        }
        let mut base_joy = [0u32; 16];
        for (id, slot) in base_joy.iter_mut().enumerate() {
            *slot = poll_joy_buttons(id as u32);
        }

        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            // Check Escape to cancel capture early.
            if poll_vk(0x1B) {
                return Err("Cancelled by Escape.".to_string());
            }

            // 1. Steering wheels / joysticks (prefer physical wheel/gamepad over accidental key taps).
            for (id, base) in base_joy.iter_mut().enumerate() {
                let cur = poll_joy_buttons(id as u32);
                let rising = cur & !*base;
                if rising != 0 {
                    let btn = rising.trailing_zeros() as u8;
                    if btn < 32 {
                        return Ok(PttBinding::JoystickButton {
                            joy_id: id as u32,
                            button_index: btn,
                        });
                    }
                }
                *base &= cur;
            }

            // 2. XInput gamepads.
            for (pad, base) in base_xinput.iter_mut().enumerate() {
                let cur = poll_xinput_buttons(pad as u8);
                let rising = cur & !*base;
                if rising != 0 {
                    let bit = rising.trailing_zeros() as u16;
                    return Ok(PttBinding::XInputButton {
                        pad: pad as u8,
                        mask: 1u16 << bit,
                    });
                }
                *base &= cur;
            }

            // 3. Keyboard & mouse side buttons.
            for vk in 0x04..=0xFEu16 {
                if !is_bindable_vk(vk) {
                    continue;
                }
                let cur = poll_vk(vk);
                if cur && !base_vk[vk as usize] {
                    return Ok(PttBinding::VirtualKey(vk));
                }
                if !cur {
                    base_vk[vk as usize] = false;
                }
            }

            thread::sleep(Duration::from_millis(15));
        }

        Err("Timed out waiting for a key, gamepad, or steering wheel button press.".to_string())
    }
}
