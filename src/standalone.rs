//! Runtime for the external, advisory-only companion. No Swofty process, DLL or game input.
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::command_bridge::{AiCommandRequest, CarSetupPatch, validate_command};
use crate::config::{AddonConfig, VoiceTriggerMode};
use crate::http_server::HttpMcpServer;
use crate::playback::PlaybackWorker;
use crate::ptt_input::{PttBinding, PttWorker, capture_next_binding};
use crate::state::AppState;
use crate::udp_listener::UdpWorker;
use serde_json::{Value, json};

pub fn run(args: impl Iterator<Item = String>) -> ExitCode {
    match launch(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("F1 Engineer: {e}");
            ExitCode::FAILURE
        }
    }
}

fn default_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(base).join("F1Engineer");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/f1-engineer")
}

fn launch(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut root = default_dir();
    let mut browser = true;
    let mut stdio = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--standalone" => {}
            "--no-browser" => browser = false,
            "--mcp" => stdio = true,
            "--data-dir" => root = PathBuf::from(args.next().ok_or("Missing data directory")?),
            "--help" | "-h" => {
                println!("f1-engineer [--no-browser | --mcp] [--data-dir DIR]");
                return Ok(());
            }
            _ => return Err(format!("Unknown option {arg}. Try --help.")),
        }
    }
    let path = AddonConfig::config_path(&root);
    let mut cfg = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<AddonConfig>(&bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AddonConfig::default(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    constrain(&mut cfg);
    let port = cfg.mcp_http_port;
    if stdio {
        return crate::mcp::standalone_stdio(port);
    }
    let cache = root.join("cache");
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    if !path.exists() {
        cfg.save(&root)?;
    }
    println!(
        "F1 Engineer | Standalone / UDP only\nData: {}\nUDP: 127.0.0.1:{}",
        root.display(),
        cfg.udp_port
    );
    let state = Arc::new(Mutex::new(AppState::new(root, cache, cfg)));
    let server = HttpMcpServer::start(state.clone());
    let start = Instant::now();
    loop {
        {
            let app = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(err) = &app.mcp_error {
                return Err(err.clone());
            }
            if app.mcp_bound_port.is_some() {
                break;
            }
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err("Dashboard failed to start".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let udp = UdpWorker::start(state.clone());
    let audio = PlaybackWorker::start(state.clone());
    let ptt = PttWorker::start(state);
    let url = format!("http://127.0.0.1:{port}/");
    println!("Dashboard: {url}\nMCP: {url}mcp\nType quit + Enter to close.");
    if browser {
        #[cfg(windows)]
        let mut open = {
            let mut cmd = Command::new("rundll32.exe");
            cmd.arg("url.dll,FileProtocolHandler");
            cmd
        };
        #[cfg(not(windows))]
        let mut open = Command::new("xdg-open");
        if let Err(e) = open.arg(&url).spawn() {
            eprintln!("Open {url} manually ({e})");
        }
    }
    // Keep receiving telemetry when launched by a desktop shortcut with no stdin.
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if matches!(line.trim(), "q" | "quit" | "exit") {
            server.shutdown();
            ptt.shutdown();
            udp.shutdown();
            audio.shutdown();
            return Ok(());
        }
    }
    loop {
        std::thread::park();
    }
}

fn constrain(cfg: &mut AddonConfig) {
    cfg.sanitize();
    cfg.standalone = true;
    cfg.mcp_http_enabled = true;
    cfg.watch_command_file = false;
    cfg.auto_strategy_allow_mfd_actions = false;
    cfg.mute_stock_engineer_radio = false;
    cfg.agy_skip_permissions = false;
    cfg.voice_trigger_mode = VoiceTriggerMode::PushToTalk;
    // A second local dashboard (e.g. SimHub) may listen on another UDP port.
    if !cfg
        .udp_forward_addr
        .parse::<std::net::SocketAddrV4>()
        .is_ok_and(|a| a.ip().is_loopback() && a.port() != 0 && a.port() != cfg.udp_port)
    {
        cfg.udp_forward_addr.clear();
    }
}

pub(crate) fn suggest(app: &mut AppState, patch: Option<&CarSetupPatch>) {
    let Some(patch) = patch.filter(|p| p.has_any_field()) else {
        return;
    };
    let req = AiCommandRequest {
        schema_version: 1,
        command_id: None,
        source: "dashboard".into(),
        created_at_utc: None,
        apply_mode: "manual".into(),
        reason: String::new(),
        car_setup_patch: Some(patch.clone()),
        pit_strategy_patch: None,
    };
    if validate_command(&req).is_empty() {
        app.suggested_setup = Some((app.tracker.session_uid, json!(patch)));
    }
}

pub(crate) fn health(app: &AppState) -> Value {
    let cfg = &app.config;
    let tracker = &app.tracker;
    let live = tracker.latest_telemetry.map(|t| {
        json!({
            "speed_kph": t.speed_kph, "throttle": t.throttle, "brake": t.brake, "gear": t.gear,
            "steer": t.steer, "engine_rpm": t.engine_rpm, "drs": t.drs
        })
    });
    let setup = app
        .suggested_setup
        .as_ref()
        .filter(|(uid, _)| *uid == tracker.session_uid)
        .map(|(_, s)| s.clone())
        .unwrap_or_else(|| json!({}));
    json!({
        "status": "ok", "standalone": true, "version": env!("CARGO_PKG_VERSION"),
        "udp_port": app.udp_bound_port, "udp_error": app.udp_error, "mcp_port": app.mcp_bound_port,
        "engineer_mode": cfg.engineer_mode.as_str(), "packets_received": tracker.packets_received,
        "last_packet_age_ms": tracker.last_packet_utc.map(|t| (chrono::Utc::now() - t).num_milliseconds().max(0)),
        "completed_laps": tracker.completed_laps.len(), "mic_listening": app.radio_hub.mic_listening,
        "last_audio_error":app.radio_hub.last_audio_error, "last_stt_error": app.radio_hub.last_stt_error, "last_export_error": app.last_export_error,
        "llm_key_set": !cfg.llm_api_key.is_empty(), "stt_key_set": !cfg.stt_api_key.is_empty(),
        "tts_key_set": !cfg.tts_api_key.is_empty(), "live": live, "suggested_setup": setup,
        "export_dir": cfg.effective_export_dir(&app.data_dir)
    })
}

pub(crate) fn settings(cfg: &AddonConfig) -> Value {
    let mut public = cfg.clone();
    public.llm_api_key.clear();
    public.stt_api_key.clear();
    public.tts_api_key.clear();
    json!(public)
}

fn merge(cfg: &AddonConfig, patch: &Value) -> Result<AddonConfig, String> {
    let updates = patch.as_object().ok_or("Expected a JSON object")?;
    let mut values = json!(cfg);
    for (key, value) in updates {
        match key.as_str() {
            "llm_api_key" | "stt_api_key" | "tts_api_key"
                if value.as_str().is_some_and(|s| s.trim().is_empty()) =>
            {
                continue;
            }
            "udp_port"
            | "sampling_mode"
            | "recent_laps_window"
            | "hotlap_selection"
            | "save_per_lap_csv"
            | "engineer_mode"
            | "engineer_language"
            | "engineer_style"
            | "engineer_custom_style_prompt"
            | "voice_ptt_binding"
            | "cli_provider"
            | "agy_model"
            | "agy_effort"
            | "persona_cards_enabled"
            | "active_persona_id"
            | "llm_base_url"
            | "llm_api_key"
            | "llm_model"
            | "stt_provider"
            | "stt_base_url"
            | "stt_api_key"
            | "stt_model"
            | "tts_provider"
            | "tts_rate"
            | "tts_volume_pct"
            | "tts_local_voice"
            | "tts_base_url"
            | "tts_api_key"
            | "tts_model"
            | "tts_voice"
            | "race_memory_enabled"
            | "race_memory_auto_capture"
            | "race_memory_auto_profile_reflection"
            | "auto_strategy_enabled"
            | "auto_strategy_lap_interval"
            | "auto_strategy_on_safety_car"
            | "auto_strategy_on_red_flag"
            | "auto_strategy_on_damage"
            | "auto_strategy_damage_threshold_pct"
            | "auto_strategy_damage_debounce_s"
            | "auto_strategy_on_final_laps"
            | "auto_strategy_final_laps_count"
            | "auto_strategy_on_weather"
            | "auto_strategy_weather_lead_min"
            | "auto_strategy_on_pre_race"
            | "auto_strategy_on_pit_window" => {}
            _ => return Err(format!("Unknown or locked setting: {key}")),
        }
        values[key.as_str()] = value.clone();
    }
    let mut next: AddonConfig =
        serde_json::from_value(values).map_err(|_| "Invalid setting type or value".to_string())?;
    if next.cli_provider != cfg.cli_provider {
        next.agy_cli_path = next.cli_provider.default_executable().into();
        if !updates.contains_key("agy_model") {
            next.agy_model.clear();
        }
    }
    constrain(&mut next);
    if !next.voice_ptt_binding.is_empty() && PttBinding::parse(&next.voice_ptt_binding).is_none() {
        return Err("Invalid binding. Use the capture button.".into());
    }
    for (provider, old, new, key) in [
        (
            "llm",
            &cfg.llm_base_url,
            &next.llm_base_url,
            &mut next.llm_api_key,
        ),
        (
            "stt",
            &cfg.stt_base_url,
            &next.stt_base_url,
            &mut next.stt_api_key,
        ),
        (
            "tts",
            &cfg.tts_base_url,
            &next.tts_base_url,
            &mut next.tts_api_key,
        ),
    ] {
        if old != new {
            let field = format!("{provider}_api_key");
            if !patch[&field].as_str().is_some_and(|v| !v.trim().is_empty()) {
                key.clear();
            }
        }
    }
    Ok(next)
}

pub(crate) fn update(app: &mut AppState, patch: &Value) -> Result<Value, String> {
    let next = merge(&app.config, patch)?;
    next.save(&app.data_dir)?;
    if app.config.tts_provider != next.tts_provider {
        app.radio_hub.last_audio_error = None;
    }
    app.config = next;
    Ok(settings(&app.config))
}

pub(crate) fn bind(state: &Arc<Mutex<AppState>>) -> Result<Value, String> {
    {
        let mut app = state.lock().unwrap_or_else(|e| e.into_inner());
        if app.radio_hub.mic_listening || app.radio_hub.ptt_bind_capturing {
            return Err("Microphone or capture is busy".into());
        }
        app.radio_hub.ptt_bind_capturing = true;
    }
    let result = capture_next_binding(Duration::from_secs(10));
    let mut app = state.lock().unwrap_or_else(|e| e.into_inner());
    app.radio_hub.ptt_bind_capturing = false;
    let binding = result?.to_config_string();
    update(&mut app, &json!({"voice_ptt_binding":binding}))?;
    Ok(json!({"binding":binding}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_cannot_grant_control_or_retarget_keys() {
        let mut cfg = AddonConfig::default();
        cfg.llm_api_key = "first".into();
        constrain(&mut cfg);
        assert_eq!(settings(&cfg)["llm_api_key"], "");
        assert!(merge(&cfg, &json!({"watch_command_file":true})).is_err());
        assert!(merge(&cfg, &json!({"standalone":false})).is_err());
        assert!(merge(&cfg, &json!({"auto_strategy_allow_mfd_actions":true})).is_err());
        let next = merge(&cfg, &json!({"llm_api_key":"","llm_model":"demo"})).unwrap();
        assert_eq!(next.llm_api_key, "first");
        assert!(next.standalone && !next.watch_command_file && !next.agy_skip_permissions);
        let next = merge(&cfg, &json!({"llm_base_url":"http://127.0.0.1:1234/v1"})).unwrap();
        assert!(next.llm_api_key.is_empty());
    }
}
