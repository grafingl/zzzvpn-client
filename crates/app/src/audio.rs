//! Пул XAudio2. Все файлы — готовые PCM16 mono 44100, встроены при сборке.
#[cfg(feature = "installer")]
#[path = "music.rs"]
pub mod music;
use crate::settings::Settings;
use std::{
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::Audio::{AudioCategory_GameEffects, WAVEFORMATEX, XAudio2::*},
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::{HRESULT, Interface},
};

#[cfg_attr(target_env = "gnu", link(name = "xaudio2_8"))]
#[cfg_attr(target_env = "msvc", link(name = "xaudio2"))]
unsafe extern "system" {
    fn XAudio2Create(out: *mut *mut std::ffi::c_void, flags: u32, processors: u32) -> HRESULT;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cue {
    Hover,
    Typing,
    Erase,
    Down,
    Up,
    Nav(usize),
    Expand,
    Collapse,
    Tab,
    Light,
    Dark,
    Switch(bool),
    Slide,
    Pick,
    Favorite(bool),
    Open,
    Close,
    Boot,
    Power,
    Working,
    Online,
    Off,
    Cancel,
    Error,
    Lost,
    Retry,
    Jam,
    Notify,
}
macro_rules! wav { ($($f:literal),+) => { &[$(include_bytes!(concat!("../assets/audio/",$f,".wav")) as &'static [u8]),+] } }
impl Cue {
    fn sounds(self) -> &'static [&'static [u8]] {
        use Cue::*;
        match self {
            Typing => wav!("key_1", "key_2", "key_3"),
            Erase => wav!("key_back"),
            Hover => wav!("tick_001", "tick_002", "tick_004"),
            Down => wav!("click_002", "click_003", "click_004"),
            Up => wav!("back_001", "back_002", "back_003"),
            Nav(0) => wav!("select_001"),
            Nav(1) => wav!("select_002"),
            Nav(2) => wav!("pluck_001"),
            Nav(3) => wav!("select_007"),
            Nav(4) => wav!("select_008"),
            Nav(_) => wav!("pluck_002"),
            Expand => wav!("open_002"),
            Collapse => wav!("close_002"),
            Tab => wav!("toggle_004"),
            Light => wav!("maximize_003"),
            Dark => wav!("minimize_003"),
            Switch(true) => wav!("toggle_001"),
            Switch(false) => wav!("toggle_002"),
            Slide => wav!("switch13", "switch14"),
            Pick => wav!("drop_001"),
            Favorite(true) => wav!("glass_003"),
            Favorite(false) => wav!("switch9"),
            Open => wav!("open_001"),
            Close => wav!("close_001"),
            Boot => wav!("maximize_005"),
            Power => wav!("switch1", "switch19"),
            Working => wav!("scroll_003"),
            Online => wav!("confirmation_002"),
            Off => wav!("minimize_005"),
            Cancel => wav!("scratch_003"),
            Error => wav!("error_003"),
            Lost => wav!("error_006"),
            Retry => wav!("maximize_006"),
            Jam => wav!("glitch_002"),
            Notify => wav!("switch_003", "switch23", "switch25", "switch35"),
        }
    }
    fn group(self) -> usize {
        match self {
            Self::Boot | Self::Notify | Self::Open | Self::Close => 2,
            Self::Power | Self::Working | Self::Online | Self::Off | Self::Cancel | Self::Retry => 3,
            Self::Error | Self::Lost | Self::Jam => 4,
            _ => 1,
        }
    }
    fn gain(self) -> f32 {
        match self {
            Self::Typing | Self::Erase => 0.24,
            Self::Hover => 0.22,
            Self::Working => 0.25,
            Self::Up => 0.29,
            Self::Slide => 0.32,
            Self::Jam => 0.38,
            _ => 0.8,
        }
    }
}
enum Msg {
    Play(Cue),
    Volume([f32; 5]),
    StopWork,
}
pub struct Audio {
    tx: SyncSender<Msg>,
    levels: [f32; 5],
    last: [Instant; 5],
    pub ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Audio {
    pub fn new(s: &Settings) -> Self {
        let (tx, rx) = sync_channel(8);
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = ready.clone();
        thread::spawn(move || {
            // SAFETY: COM, движок и голоса создаются и уничтожаются в одном потоке.
            unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
                if let Some(mut pool) = Pool::new() {
                    flag.store(true, std::sync::atomic::Ordering::Release);
                    let mut target = [0.; 5];
                    let mut levels = target;
                    let mut seq = std::collections::HashMap::<Cue, usize>::new();
                    loop {
                        let smoothing = target != levels;
                        let msg = rx.recv_timeout(if smoothing {
                            Duration::from_millis(8)
                        } else {
                            Duration::from_secs(3600)
                        });
                        match msg {
                            Ok(Msg::Volume(v)) => {
                                if levels == [0.; 5] || v == [0.; 5] {
                                    levels = v;
                                }
                                target = v;
                            }
                            Ok(Msg::Play(c)) => {
                                let next = seq.entry(c).or_default();
                                pool.play(c, *next, &levels);
                                *next = next.wrapping_add(1);
                            }
                            Ok(Msg::StopWork) => pool.stop_work(),
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                            _ => {}
                        }
                        for (level, t) in levels.iter_mut().zip(target) {
                            *level = if (*level - t).abs() < 0.01 { t } else { *level + (t - *level) * 0.35 };
                        }
                        pool.volume(&levels);
                    }
                }
                CoUninitialize();
            }
        });
        let mut a = Self { tx, levels: [-1.; 5], last: [Instant::now() - Duration::from_secs(2); 5], ready };
        a.sync(s);
        a.play(Cue::Boot);
        a
    }
    pub fn sync(&mut self, s: &Settings) {
        let v = if s.mute { [0.; 5] } else { s.volume };
        if self.levels != v && self.tx.try_send(Msg::Volume(v)).is_ok() {
            self.levels = v;
        }
    }
    pub fn play(&mut self, c: Cue) {
        if self.levels[0] == 0. || self.levels[c.group()] == 0. {
            return;
        }
        let (i, ms) = match c {
            Cue::Typing | Cue::Erase => (4, 28),
            Cue::Hover => (0, 115),
            Cue::Slide => (1, 95),
            Cue::Down => (2, 65),
            Cue::Up => (3, 72),
            _ => (0, 0),
        };
        if ms > 0 {
            if self.last[i].elapsed() < Duration::from_millis(ms) {
                return;
            }
            self.last[i] = Instant::now();
        }
        let _ = self.tx.try_send(Msg::Play(c));
    }
    pub fn stop_work(&self) {
        let _ = self.tx.try_send(Msg::StopWork);
    }
}
struct Pool {
    voices: Vec<(IXAudio2SourceVoice, Cue)>,
    master: IXAudio2MasteringVoice,
    _engine: IXAudio2,
}
impl Pool {
    fn new() -> Option<Self> {
        // SAFETY: владение COM-ссылкой передаётся IXAudio2. Все голоса уничтожаются в Drop.
        unsafe {
            let mut raw = std::ptr::null_mut();
            XAudio2Create(&mut raw, 0, XAUDIO2_DEFAULT_PROCESSOR).ok().ok()?;
            let engine = IXAudio2::from_raw(raw);
            let mut master = None;
            engine.CreateMasteringVoice(&mut master, 0, 0, 0, None, None, AudioCategory_GameEffects).ok()?;
            let mut p = Self { voices: vec![], master: master?, _engine: engine };
            let fmt = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: 44100,
                nAvgBytesPerSec: 88200,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            for _ in 0..8 {
                let mut voice = None;
                p._engine.CreateSourceVoice(&mut voice, &fmt, 0, 1., None, None, None).ok()?;
                p.voices.push((voice?, Cue::Hover));
            }
            Some(p)
        }
    }
    fn volume(&self, v: &[f32; 5]) {
        // SAFETY: голоса живут вместе с пулом.
        for (voice, c) in &self.voices {
            unsafe {
                let _ = voice.SetVolume(v[0] * v[c.group()] * c.gain(), 0);
            }
        }
    }
    fn stop_work(&mut self) {
        for (voice, c) in &self.voices {
            if *c == Cue::Working {
                unsafe {
                    let _ = voice.Stop(0, 0);
                    let _ = voice.FlushSourceBuffers();
                }
            }
        }
    }
    fn play(&mut self, c: Cue, index: usize, v: &[f32; 5]) {
        let all = c.sounds();
        let data = &all[index % all.len()][44..];
        // Отдельные каналы для нажатий и статусов, чтобы наведение не вытеснило ошибку.
        let range = if matches!(c, Cue::Typing | Cue::Erase) {
            2..3
        } else if c.group() == 1 {
            0..2
        } else {
            4..8
        };
        for (voice, last) in &mut self.voices[range] {
            // SAFETY: PCM ссылается на статические байты на протяжении всей работы XAudio2.
            unsafe {
                let mut state = XAUDIO2_VOICE_STATE::default();
                voice.GetState(&mut state, XAUDIO2_VOICE_NOSAMPLESPLAYED);
                if state.BuffersQueued > 0 {
                    continue;
                }
                let buffer = XAUDIO2_BUFFER {
                    Flags: 0,
                    AudioBytes: data.len() as u32,
                    pAudioData: data.as_ptr(),
                    ..Default::default()
                };
                *last = c;
                let _ = voice.SetVolume(v[0] * v[c.group()] * c.gain(), 0);
                let _ = voice.SubmitSourceBuffer(&buffer, None);
                let _ = voice.Start(0, 0);
                break;
            }
        }
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe {
            for (v, _) in &self.voices {
                v.DestroyVoice();
            }
            self.master.DestroyVoice();
        }
    }
}
#[test]
fn typing_respects_levels_and_does_not_queue_bursts() {
    let (tx, rx) = sync_channel(8);
    let mut audio =
        Audio { tx, levels: [-1.; 5], last: [Instant::now() - Duration::from_secs(2); 5], ready: Default::default() };
    let mut settings = Settings::default();
    audio.sync(&settings);
    assert!(matches!(rx.try_recv(),Ok(Msg::Volume(levels)) if levels[0]==0.05));
    audio.play(Cue::Boot);
    assert!(matches!(rx.try_recv(), Ok(Msg::Play(Cue::Boot))));
    for _ in 0..50 {
        audio.play(Cue::Typing);
    }
    assert!(matches!(rx.try_recv(), Ok(Msg::Play(Cue::Typing))));
    assert!(rx.try_recv().is_err());
    for (mute, master, buttons) in [(true, 1., 1.), (false, 0., 1.), (false, 1., 0.)] {
        settings.mute = mute;
        settings.volume[0] = master;
        settings.volume[1] = buttons;
        audio.sync(&settings);
        audio.last[4] = Instant::now() - Duration::from_secs(1);
        audio.play(Cue::Typing);
        audio.play(Cue::Erase);
        assert!(rx.try_iter().all(|m| matches!(m, Msg::Volume(_))));
    }
}

#[test]
fn check_embedded_samples() {
    use Cue::*;
    let cues = [
        Hover,
        Typing,
        Erase,
        Down,
        Up,
        Nav(0),
        Nav(1),
        Nav(2),
        Nav(3),
        Nav(4),
        Nav(5),
        Expand,
        Collapse,
        Tab,
        Light,
        Dark,
        Switch(false),
        Switch(true),
        Slide,
        Pick,
        Favorite(false),
        Favorite(true),
        Open,
        Close,
        Boot,
        Power,
        Working,
        Online,
        Off,
        Cancel,
        Error,
        Lost,
        Retry,
        Jam,
        Notify,
    ];
    let mut files = std::collections::HashSet::new();
    for cue in cues {
        for &wav in cue.sounds() {
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[20..24], &[1, 0, 1, 0]);
            assert_eq!(&wav[24..28], &44100u32.to_le_bytes());
            assert_eq!(&wav[34..40], b"\x10\0data");
            assert_eq!(wav.len() - 44, u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize);
            assert!(wav[44..].iter().any(|b| *b != 0));
            files.insert(wav);
        }
    }
    assert_eq!(files.len(), 48);
}

/// Проверяет весь тракт до системного микшера. Мастер тестового движка заглушён.
#[test]
#[ignore = "requires a Windows playback device"]
fn play_every_sample() {
    use Cue::*;
    let cues = [
        Hover,
        Typing,
        Erase,
        Down,
        Up,
        Nav(0),
        Nav(1),
        Nav(2),
        Nav(3),
        Nav(4),
        Nav(5),
        Expand,
        Collapse,
        Tab,
        Light,
        Dark,
        Switch(false),
        Switch(true),
        Slide,
        Pick,
        Favorite(false),
        Favorite(true),
        Open,
        Close,
        Boot,
        Power,
        Working,
        Online,
        Off,
        Cancel,
        Error,
        Lost,
        Retry,
        Jam,
        Notify,
    ];
    // SAFETY: локальный граф XAudio2 с одним владельцем, PCM встроены в бинарник.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let mut pool = Pool::new().expect("XAudio2 device");
        pool.master.SetVolume(0., 0).unwrap();
        let mut count = 0;
        for c in cues {
            for (index, data) in c.sounds().iter().enumerate() {
                let voice = if matches!(c, Typing | Erase) {
                    2
                } else if c.group() == 1 {
                    0
                } else {
                    4
                };
                let mut state = XAUDIO2_VOICE_STATE::default();
                pool.voices[voice].0.GetState(&mut state, 0);
                let before = state.SamplesPlayed;
                pool.play(c, index, &[0.01; 5]);
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    thread::sleep(Duration::from_millis(10));
                    pool.voices[voice].0.GetState(&mut state, 0);
                    if state.BuffersQueued == 0 {
                        break;
                    }
                    assert!(Instant::now() < deadline, "timeout {c:?}");
                }
                let after = state.SamplesPlayed;
                let wanted = ((data.len() - 44) / 2) as u64;
                assert!(
                    after == wanted || after.saturating_sub(before) == wanted,
                    "sample count {c:?} {before} {after} {wanted}"
                );
                count += 1;
            }
        }
        assert_eq!(count, 48);
        drop(pool);
        CoUninitialize();
    }
}
