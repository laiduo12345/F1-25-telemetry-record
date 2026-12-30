//! Standalone radio output. Only synthesized audio reaches the default audio device.
//! The worker never consults the game, forwards actions or holds AppState while playing.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::config::TtsProvider;
use crate::radio_hub::RadioHub;
use crate::state::AppState;
use crate::voice_io::{build_pcm16_mono_wav, synthesize_radio_wav};

// Serialize the diagnostic line with normal replies, including concurrent HTTP requests.
static SPEAKER: Mutex<()> = Mutex::new(());

pub struct PlaybackWorker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PlaybackWorker {
    pub fn start(state: Arc<Mutex<AppState>>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("f1-standalone-radio".into())
            .spawn(move || {
                while !stopping.load(Ordering::Relaxed) {
                    let clip = {
                        let mut app = state.lock().unwrap_or_else(|e| e.into_inner());
                        let enabled = app.config.tts_provider != TtsProvider::TextOnly;
                        let volume = app.config.tts_volume_pct;
                        next_clip(&mut app.radio_hub, enabled).map(|wav| (wav, volume))
                    };
                    let Some((wav, volume)) = clip else {
                        thread::park_timeout(Duration::from_millis(75));
                        continue;
                    };
                    if let Err(error) = play(&wav, volume) {
                        eprintln!("Radio playback failed: {error}");
                        let mut app = state.lock().unwrap_or_else(|e| e.into_inner());
                        app.radio_hub.last_audio_error = Some(error.clone());
                        app.radio_hub.broadcast_sse(
                            "playback_error",
                            &serde_json::json!({ "error": error }),
                        );
                    }
                }
            })
            .expect("Unable to start standalone audio worker");
        Self {
            stop,
            thread: Some(handle),
        }
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

impl Drop for PlaybackWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

fn next_clip(hub: &mut RadioHub, enabled: bool) -> Option<Vec<u8>> {
    if hub.mic_listening {
        return None;
    }
    while let Some(item) = hub.pop_outbound() {
        if !item.has_audio {
            continue;
        }
        let Some(wav) = hub.audio_clips.remove(&item.id) else {
            continue;
        };
        if !enabled || !item.live_actions.is_empty() || !item.run_game_command.is_empty() {
            continue;
        }
        // A slow model or a queue of long clips can leave obsolete advice behind.
        // Skip speaking it, keeping the original answer visible in the radio history.
        if let Some(r) = hub.requests.iter().rev().find(|r| r.id == item.id)
            && let Ok(created) = DateTime::parse_from_rfc3339(&r.created_at_utc)
        {
            let max_age_s = if r.source.starts_with("auto_strategy:") {
                45
            } else {
                180
            };
            if Utc::now().signed_duration_since(created).num_seconds() > max_age_s {
                continue;
            }
        }
        return Some(wav);
    }
    None
}

/// Use the selected voice, gain and output device, without creating a mock race request.
pub fn test_audio(state: &Arc<Mutex<AppState>>) -> Result<(), String> {
    let (config, cache) = {
        let app = state.lock().unwrap_or_else(|e| e.into_inner());
        (app.config.clone(), app.cache_dir.clone())
    };
    if config.tts_provider == TtsProvider::TextOnly {
        return Err("Select a TTS provider to enable audio.".into());
    }
    let line = if config.engineer_language == "en" {
        "Radio check. Can you hear me?"
    } else {
        "无线电测试，能听到我说话吗？"
    };
    let wav = synthesize_radio_wav(&config, &cache, line)?
        .ok_or("No speech returned. Check the selected TTS provider and voice.")?;
    play(&wav, config.tts_volume_pct)
}

fn play(wav: &[u8], volume: u16) -> Result<(), String> {
    let audio = normalize(wav, volume)
        .ok_or("Expected a 16-bit PCM WAV clip, mono or stereo, up to 60 seconds.")?;
    let _speaker = SPEAKER.lock().unwrap_or_else(|e| e.into_inner());
    play_device(&audio)
}

// Rebuild a canonical header before calling PlaySoundW, which accepts a pointer
// without a length. Cloud TTS can include metadata, padding and streaming lengths.
fn normalize(wav: &[u8], volume: u16) -> Option<Vec<u8>> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut chunks = &wav[12..];
    let mut format = None;
    loop {
        let tag = chunks.get(..4)?;
        let size = u32::from_le_bytes(chunks.get(4..8)?.try_into().ok()?);
        chunks = &chunks[8..];
        let len = if tag == b"data" && size == u32::MAX {
            chunks.len()
        } else {
            usize::try_from(size).ok()?
        };
        let data = chunks.get(..len)?;
        if tag == b"fmt " {
            let encoding = u16::from_le_bytes(data.get(..2)?.try_into().ok()?);
            let channels = u16::from_le_bytes(data.get(2..4)?.try_into().ok()?);
            let rate = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
            let bits = u16::from_le_bytes(data.get(14..16)?.try_into().ok()?);
            if encoding != 1 || !(1..=2).contains(&channels) || bits != 16 {
                return None;
            }
            if !(8000..=96000).contains(&rate) {
                return None;
            }
            format = Some((usize::from(channels) * 2, rate));
        } else if tag == b"data" {
            let (stride, rate) = format?;
            if len == 0 || !len.is_multiple_of(stride) || len / stride > rate as usize * 60 {
                return None;
            }
            let mut mono = Vec::with_capacity(len / stride * 2);
            let gain = i32::from(volume.clamp(20, 400));
            for frame in data.chunks_exact(stride) {
                let left = i32::from(i16::from_le_bytes([frame[0], frame[1]]));
                let sample = if stride == 4 {
                    (left + i32::from(i16::from_le_bytes([frame[2], frame[3]]))) / 2
                } else {
                    left
                };
                let scaled = (sample * gain / 100).clamp(-32768, 32767) as i16;
                mono.extend_from_slice(&scaled.to_le_bytes());
            }
            return Some(build_pcm16_mono_wav(rate, &mono));
        }
        chunks = chunks.get(len.checked_add(len % 2)?..)?;
    }
}

#[cfg(windows)]
fn play_device(wav: &[u8]) -> Result<(), String> {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut std::ffi::c_void, flags: u32) -> i32;
    }
    const SND_MEMORY: u32 = 0x0004;
    const SND_NODEFAULT: u32 = 0x0002;
    // SAFETY: SND_MEMORY treats sound as a WAV buffer. Synchronous playback
    // completes before this owned, normalized buffer can be dropped.
    let ok = unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err("WinMM playback failed. Check the default output device.".into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn play_device(wav: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut player = Command::new("aplay")
        .arg("-q")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to start aplay (alsa-utils): {e}"))?;
    let written = player.stdin.take().unwrap().write_all(wav);
    let status = player.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("aplay exited with {status}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio_hub::{LiveGameActions, RadioRequestStatus};

    #[test]
    fn gain_saturates_and_metadata_is_stripped() {
        let pcm = [0xff, 0x7f, 0, 0x80, 1, 0];
        let mut wav = build_pcm16_mono_wav(24000, &pcm);
        wav.splice(36..36, *b"JUNK\x01\0\0\0x\0");
        let riff_len = (wav.len() as u32 - 8).to_le_bytes();
        wav[4..8].copy_from_slice(&riff_len);
        assert_eq!(
            normalize(&wav, 100).unwrap(),
            build_pcm16_mono_wav(24000, &pcm)
        );
        assert_eq!(
            &normalize(&wav, 200).unwrap()[44..],
            &[255, 127, 0, 128, 2, 0]
        );
        assert_eq!(
            &normalize(&wav, 50).unwrap()[44..],
            &[255, 63, 0, 192, 0, 0]
        );
    }

    #[test]
    fn stereo_to_mono_averages_both_channels() {
        let mut wav = build_pcm16_mono_wav(16000, &[6, 0, 2, 0]);
        wav[22] = 2;
        wav[28..32].copy_from_slice(&64000u32.to_le_bytes());
        wav[32] = 4;
        assert_eq!(
            normalize(&wav, 100).unwrap(),
            build_pcm16_mono_wav(16000, &[4, 0])
        );
    }

    #[test]
    fn rejects_truncated_or_malformed_audio() {
        let mut wav = build_pcm16_mono_wav(24000, &[1, 2, 3, 4]);
        for end in 0..wav.len() {
            assert!(normalize(&wav[..end], 100).is_none());
        }
        wav[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(normalize(&wav, 100).unwrap().len(), 48);
        wav[20] = 3; // IEEE float
        assert!(normalize(&wav, 100).is_none());
    }

    #[test]
    fn only_fresh_speech_plays_once_after_mic_release() {
        let mut hub = RadioHub::new();
        let wav = build_pcm16_mono_wav(16000, &[1, 2]);
        let req = hub.create_request(
            "auto_strategy:pit",
            "Pit?".into(),
            "Monza".into(),
            7,
            RadioRequestStatus::PendingMcp,
        );
        hub.requests[0].created_at_utc = "2000-01-01T00:00:00Z".into();
        hub.mark_replied(
            Some(&req.id),
            "test",
            "stale".into(),
            None,
            None,
            0,
            Some(wav.clone()),
            Default::default(),
        );
        let action = LiveGameActions {
            brake_bias_ratio: 0.55,
            ..Default::default()
        };
        hub.enqueue_live_actions(0, action.clone());
        hub.enqueue_standalone_radio("test", "skip".into(), None, 0, Some(wav.clone()), action);
        hub.enqueue_standalone_radio(
            "test",
            "now".into(),
            None,
            0,
            Some(wav.clone()),
            Default::default(),
        );
        hub.mic_listening = true;
        assert!(next_clip(&mut hub, true).is_none());
        hub.mic_listening = false;
        assert_eq!(next_clip(&mut hub, true), Some(wav));
        assert!(hub.outbound_queue.is_empty());
        assert!(next_clip(&mut hub, true).is_none());
    }
}
