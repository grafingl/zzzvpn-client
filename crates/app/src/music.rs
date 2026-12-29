//! Installer-only music. The decoder and its XAudio2 graph live on one worker.
//! One immutable buffer points at the exact decoded loop, without MP3 delay or padding.
use super::*;
use std::io::{Cursor, ErrorKind};
use std::sync::{
    Arc,
    atomic::{
        AtomicBool, AtomicU8,
        Ordering::{Acquire, Release},
    },
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions, io::MediaSourceStream,
    meta::MetadataOptions, probe::Hint,
};

const INSTALL: &[u8] = include_bytes!("../assets/setup/Setup-Loop.mp3");
const UPDATE: &[u8] = include_bytes!("../assets/setup/Update-Loop.mp3");
pub const INITIAL: u8 = 1;

struct Control {
    target: AtomicU8,
    quit: AtomicBool,
    failed: AtomicBool,
}

pub struct Music {
    update: bool,
    ctl: Arc<Control>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Music {
    pub fn new(update: bool, silent: bool) -> Self {
        let ctl = Arc::new(Control {
            target: AtomicU8::new(if silent { 0 } else { INITIAL }),
            quit: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        let worker = if silent { None } else { Self::spawn(&ctl, update, play_loop) };
        Self { update, ctl, worker }
    }
    fn spawn(
        ctl: &Arc<Control>,
        update: bool,
        run: fn(&Control, bool) -> Option<()>,
    ) -> Option<thread::JoinHandle<()>> {
        let control = ctl.clone();
        let worker = thread::Builder::new()
            .name("installer-music".into())
            .spawn(move || {
                if run(&control, update).is_none() && !control.quit.load(Acquire) {
                    control.failed.store(true, Release);
                }
            })
            .ok();
        if worker.is_none() {
            ctl.failed.store(true, Release);
        }
        worker
    }
    pub fn sync(&mut self, mute: bool, level: u8) {
        let target = if mute { 0 } else { level.min(100) };
        self.ctl.target.store(target, Release);
        if target > 0 && self.worker.is_none() && !self.failed() {
            self.worker = Self::spawn(&self.ctl, self.update, play_loop);
        }
    }
    pub fn failed(&self) -> bool {
        self.ctl.failed.load(Acquire)
    }
}
impl Drop for Music {
    fn drop(&mut self) {
        self.ctl.quit.store(true, Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn decode(track: &'static [u8], stop: &AtomicBool) -> Option<Vec<i16>> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(track)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let options = FormatOptions { enable_gapless: true, ..Default::default() };
    let mut reader =
        symphonia::default::get_probe().format(&hint, source, &options, &MetadataOptions::default()).ok()?.format;
    let params = &reader.default_track()?.codec_params;
    if params.sample_rate != Some(44100) {
        return None;
    }
    let mut decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default()).ok()?;
    let frames = usize::try_from(params.n_frames?).ok()?;
    if !(1..=44100 * 300).contains(&frames) {
        return None;
    }
    let mut pcm = Vec::with_capacity(frames * 2);
    let mut scratch = None;
    while !stop.load(Acquire) {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return None,
        };
        let decoded = decoder.decode(&packet).ok()?;
        if decoded.spec().channels.count() != 2 || decoded.spec().rate != 44100 {
            return None;
        }
        let interleaved =
            scratch.get_or_insert_with(|| SampleBuffer::<i16>::new(decoded.capacity() as u64, *decoded.spec()));
        interleaved.copy_interleaved_ref(decoded);
        pcm.extend_from_slice(interleaved.samples());
    }
    if stop.load(Acquire) || pcm.len() != frames * 2 {
        return None;
    }
    // Bring both sides to zero within the last/first 0.36 ms, preserving the beat length.
    for i in 0..16 {
        for channel in 0..2 {
            for j in [2 * i + channel, (frames - 1 - i) * 2 + channel] {
                pcm[j] = (i32::from(pcm[j]) * i as i32 / 16) as i16;
            }
        }
    }
    Some(pcm)
}

struct Com;
impl Com {
    fn init() -> Option<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        }
        Some(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct Graph {
    voice: Option<IXAudio2SourceVoice>,
    master: IXAudio2MasteringVoice,
    _engine: IXAudio2,
    // These samples must outlive DestroyVoice, including during early returns.
    samples: Vec<i16>,
}
impl Graph {
    fn open(samples: Vec<i16>, test_mute: bool) -> Option<Self> {
        unsafe {
            let mut raw = std::ptr::null_mut();
            XAudio2Create(&mut raw, 0, XAUDIO2_DEFAULT_PROCESSOR).ok().ok()?;
            let engine = IXAudio2::from_raw(raw);
            let mut master = None;
            engine.CreateMasteringVoice(&mut master, 0, 0, 0, None, None, AudioCategory_GameEffects).ok()?;
            let mut graph = Self { voice: None, master: master?, _engine: engine, samples };
            if test_mute {
                graph.master.SetVolume(0., 0).ok()?;
            }
            let fmt = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 2,
                nSamplesPerSec: 44100,
                nAvgBytesPerSec: 176400,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            graph._engine.CreateSourceVoice(&mut graph.voice, &fmt, 0, 1., None, None, None).ok()?;
            let voice = graph.voice.as_ref()?;
            let buffer = XAUDIO2_BUFFER {
                AudioBytes: (graph.samples.len() * 2) as u32,
                pAudioData: graph.samples.as_ptr().cast(),
                LoopLength: (graph.samples.len() / 2) as u32,
                LoopCount: XAUDIO2_LOOP_INFINITE,
                ..Default::default()
            };
            voice.SetVolume(0., 0).ok()?;
            voice.SubmitSourceBuffer(&buffer, None).ok()?;
            voice.Start(0, 0).ok()?;
            Some(graph)
        }
    }
    fn gain(&self, value: f32) -> Option<()> {
        unsafe { self.voice.as_ref()?.SetVolume(value, 0).ok() }
    }
}
impl Drop for Graph {
    fn drop(&mut self) {
        unsafe {
            if let Some(voice) = self.voice.take() {
                let _ = voice.Stop(0, 0);
                voice.DestroyVoice();
            }
            self.master.DestroyVoice();
        }
    }
}

fn play_loop(control: &Control, update: bool) -> Option<()> {
    let samples = decode(if update { UPDATE } else { INSTALL }, &control.quit)?;
    let _com = Com::init()?;
    let graph = Graph::open(samples, false)?;
    let started = Instant::now();
    let mut level = 0.;
    loop {
        let closing = control.quit.load(Acquire);
        let fade = (started.elapsed().as_secs_f32() / 0.85).min(1.);
        let wanted = if closing { 0. } else { f32::from(control.target.load(Acquire)) * 0.01 * fade };
        let rate = if closing {
            0.67
        } else if wanted == 0. {
            0.55
        } else {
            0.26
        };
        let diff = wanted - level;
        let new = if diff.abs() < 0.0002 { wanted } else { level + diff * rate };
        if new != level {
            graph.gain(new)?;
            level = new;
        }
        if closing && level == 0. {
            break;
        }
        thread::sleep(Duration::from_millis(if level == wanted && fade == 1. { 22 } else { 8 }));
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_music_lengths_and_continuous_edges() {
        for (src, n) in [(INSTALL, 4_181_333), (UPDATE, 7_761_600)] {
            let samples = decode(src, &AtomicBool::new(false)).expect("gapless stereo");
            assert_eq!(samples.len(), n * 2);
            assert!(samples.iter().any(|v| v.unsigned_abs() > 3000));
            assert_eq!(&samples[..2], &[0, 0]);
            assert_eq!(&samples[samples.len() - 2..], &[0, 0]);
        }
        assert!(decode(b"bad", &AtomicBool::new(false)).is_none());
        assert!(decode(INSTALL, &AtomicBool::new(true)).is_none());
    }
    #[test]
    fn silent_preview_and_volume_memory() {
        let mut player = Music::new(true, true);
        assert!(player.worker.is_none());
        player.sync(true, 80);
        assert_eq!(player.ctl.target.load(Acquire), 0);
        player.sync(false, 0);
        assert!(player.worker.is_none());
        assert_eq!(INITIAL, 1);
    }
    #[test]
    fn unavailable_device_and_retry_do_not_restart_music() {
        let mut player = Music::new(false, true);
        let ctl = player.ctl.clone();
        let job = Music::spawn(&ctl, false, |_, _| None).unwrap();
        job.join().unwrap();
        assert!(player.failed());
        player.sync(false, 30);
        assert!(player.worker.is_none());
        let mut player = Music::new(true, true);
        player.worker = Music::spawn(&player.ctl, true, |ctl, selected| {
            assert!(selected);
            while !ctl.quit.load(Acquire) {
                thread::sleep(Duration::from_millis(5));
            }
            Some(())
        });
        let first = player.worker.as_ref().unwrap().thread().id();
        for (mute, level, expected) in
            [(false, INITIAL, 1), (false, 72, 72), (true, 72, 0), (false, 72, 72), (false, 0, 0), (false, 100, 100)]
        {
            player.sync(mute, level);
            assert_eq!(player.ctl.target.load(Acquire), expected);
            assert_eq!(player.worker.as_ref().unwrap().thread().id(), first);
        }
        let ctl = player.ctl.clone();
        drop(player);
        assert!(ctl.quit.load(Acquire));
    }
    #[test]
    #[ignore = "Two actual loop boundaries on a muted XAudio2 graph"]
    fn music_wraps_on_device() {
        let _com = Com::init().unwrap();
        let graphs =
            [INSTALL, UPDATE].map(|src| Graph::open(decode(src, &AtomicBool::new(false)).unwrap(), true).unwrap());
        for graph in &graphs {
            graph.gain(f32::from(INITIAL) * 0.01).unwrap();
        }
        let start = Instant::now();
        let mut done = [false; 2];
        while !done.iter().all(|v| *v) {
            assert!(start.elapsed() < Duration::from_secs(198));
            thread::sleep(Duration::from_millis(130));
            for (i, g) in graphs.iter().enumerate() {
                if done[i] {
                    continue;
                }
                let mut state = XAUDIO2_VOICE_STATE::default();
                unsafe { g.voice.as_ref().unwrap().GetState(&mut state, 0) };
                let queued = state.BuffersQueued;
                assert_eq!(queued, 1);
                let played = state.SamplesPlayed;
                if played > g.samples.len() as u64 / 2 + 44100 {
                    done[i] = true;
                    println!("Music loop {} still queued after {} frames", i + 1, played);
                }
            }
        }
    }
}
