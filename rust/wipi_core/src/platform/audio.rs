//! 音频后端：MIDI 用 rustysynth 软合成，PCM 由本模块自己混音，最后作为一个无限的立体声
//! 源交给 rodio（AAudio）输出。
//!
//! 和旧版（墙钟调度线程 + 单个共享合成器 + 单个 PCM 队列）相比，这里改了四件事：
//!
//! 1. **时间轴由音频回调驱动**：事件按“已渲染的采样数”推进，不再依赖调度线程的 `Instant`。
//!    线程被抢占、CPU 吃紧时节奏只会变慢，不会抖；循环点按采样数计算，不会漂移。
//! 2. **每个播放独占一个合成器**：旧版所有播放共用一个合成器，SFX 的 program change /
//!    音量 CC 会改掉 BGM 的音色，SFX 停止时发的 All Sound Off 还会把同号通道上的 BGM 一起切断。
//! 3. **PCM 自己混音**：旧版只有一个 `Player`，PCM 只能排队依次播放（音效延迟、叠音变成排队），
//!    而且 Stop 清不掉已经排进去的 PCM，表现为“循环动作结束后声音还在响”。
//! 4. **停止是淡出而不是硬切**：MIDI 120ms、PCM 5ms 的线性淡出，没有爆音，也不会拖尾。

use std::{
    collections::VecDeque,
    fs::File,
    num::NonZero,
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use wie_backend::{AudioCommand, AudioEventData, AudioHandle, AudioSequence, TimedAudioEvent};

const SAMPLE_RATE: u32 = 44100;
/// 时间轴推进的粒度，等于 rustysynth 的块大小（约 1.45ms），所以每次 render 刚好一块。
const BLOCK_FRAMES: usize = 64;
/// 每次向 rodio 交付的帧数（8 块，约 11.6ms）
const CHUNK_FRAMES: usize = BLOCK_FRAMES * 8;
/// 同时存在的合成器数量：一个 BGM + 若干音效（含正在淡出的）
const MAX_SYNTHS: usize = 6;
/// 同时发声的 PCM 数量上限，超出时最早的那个被顶掉
const MAX_PCM_VOICES: usize = 16;
/// 被停止的 MIDI 播放的淡出时长
const MIDI_STOP_FADE: u32 = SAMPLE_RATE * 12 / 100;
/// 被停止的 PCM 的淡出时长（只为避免爆音）
const PCM_STOP_FADE: u32 = SAMPLE_RATE / 200;
/// 序列自然播完后，合成器继续渲染的尾音时长
const MIDI_TAIL: u32 = SAMPLE_RATE * 3 / 2;

// ───────────────────────────── 诊断（写进会话日志，见 diag_report） ─────────────────────────────
//
// 日志里只看到“引擎在渲染、电平正常”，却听不到声音时，需要知道：输出流到底是按什么配置打开的、
// 流有没有报过错（rodio 没开 tracing 特性，流错误只会 eprintln，在 Android 上等于丢失）、
// 游戏到底放了哪些序列、渲染速度是不是真的追得上实时。这些都记在这里。

#[derive(Default)]
struct Stats {
    /// 输出流：打开成功时的配置，或失败原因
    sink: String,
    soundfont: String,
    stream_errors: u64,
    last_error: String,
    play_cmds: u64,
    stop_cmds: u64,
    midi_events: u64,
    note_ons: u64,
    voices_started: u64,
    /// 已渲染的帧数 / 其中最大电平
    frames: u64,
    peak: f32,
    /// 第一次渲染的时刻，用来算“渲染速度 / 实时速度”
    first_render: Option<Instant>,
    last_render: Option<Instant>,
    started: Option<Instant>,
    /// 前若干条事件：游戏放了什么、测试音什么时候播
    events: Vec<String>,
}

static STATS: Mutex<Option<Stats>> = Mutex::new(None);
const MAX_EVENTS: usize = 40;

fn with_stats(f: impl FnOnce(&mut Stats)) {
    if let Ok(mut g) = STATS.lock() {
        f(g.get_or_insert_with(Stats::default));
    }
}

fn note(what: String) {
    with_stats(|st| {
        if st.events.len() < MAX_EVENTS {
            let t = st.started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
            st.events.push(format!("[+{t:.1}s] {what}"));
        }
    });
}

fn reset_stats() {
    if let Ok(mut g) = STATS.lock() {
        *g = Some(Stats { started: Some(Instant::now()), ..Stats::default() });
    }
}

/// 音频诊断报告（游戏结束后仍可取到最后一局的）
pub fn diag_report() -> String {
    let g = STATS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(st) = g.as_ref() else {
        return String::new();
    };
    let wall = match (st.first_render, st.last_render) {
        (Some(a), Some(b)) => b.duration_since(a).as_secs_f32(),
        _ => 0.0,
    };
    let rendered = st.frames as f32 / SAMPLE_RATE as f32;
    let mut out = String::new();
    out.push_str(&format!("sink: {}\n", if st.sink.is_empty() { "(not opened)" } else { &st.sink }));
    out.push_str(&format!("soundfont: {}\n", if st.soundfont.is_empty() { "-" } else { &st.soundfont }));
    out.push_str(&format!(
        "stream_errors={} last_error={}\n",
        st.stream_errors,
        if st.last_error.is_empty() { "-" } else { &st.last_error }
    ));
    out.push_str(&format!(
        "play_cmds={} stop_cmds={} midi_events={} note_ons={} pcm_voices_started={}\n",
        st.play_cmds, st.stop_cmds, st.midi_events, st.note_ons, st.voices_started
    ));
    out.push_str(&format!(
        "rendered={rendered:.1}s wall={wall:.1}s ratio={:.2} peak_max={:.3}\n",
        if wall > 0.5 { rendered / wall } else { 0.0 },
        st.peak
    ));
    for e in &st.events {
        out.push_str(e);
        out.push('\n');
    }
    out
}

/// 打开默认输出：带错误回调（把流错误记下来），失败时退回 rodio 自带的多配置重试
fn open_sink() -> Result<MixerDeviceSink, String> {
    let first = DeviceSinkBuilder::from_default_device().and_then(|b| {
        b.with_error_callback(|err| {
            tracing::warn!("audio stream error: {err}");
            with_stats(|st| {
                st.stream_errors += 1;
                st.last_error = err.to_string();
            });
            note(format!("stream error: {err}"));
        })
        .open_stream()
    });
    let sink = match first {
        Ok(s) => Ok(s),
        Err(e) => {
            note(format!("default sink failed ({e}); retrying with fallbacks"));
            DeviceSinkBuilder::open_default_sink().map_err(|e2| format!("{e2}"))
        }
    }?;
    let c = sink.config();
    let info = format!("ok rate={} ch={} buf={:?} fmt={:?}", c.sample_rate(), c.channel_count(), c.buffer_size(), c.sample_format());
    with_stats(|st| st.sink = info.clone());
    tracing::info!("audio sink: {info}");
    Ok(sink)
}

/// 「测试声音」：不经过游戏、音色库、游戏内音量，直接用同一条输出路径放三声短促的哔声。
/// 立即返回；真正的播放在后台线程里（约 1.6 秒）。能听到 → 输出通路没问题，问题在游戏的声音数据/音色/游戏内设置；
/// 听不到 → 手机媒体音量、静音、输出设备或系统对本应用的限制。
pub fn play_test_tone() -> String {
    std::thread::Builder::new()
        .name("wie-audio-test".into())
        .spawn(|| {
            note("test tone: start".to_string());
            let sink = match open_sink() {
                Ok(s) => s,
                Err(e) => {
                    with_stats(|st| st.sink = format!("FAILED: {e}"));
                    note(format!("test tone: cannot open output: {e}"));
                    return;
                }
            };
            let (tx, rx) = channel();
            let (done_tx, done_rx) = channel();
            let player = Player::connect_new(sink.mixer());
            let mut engine = Engine::new(None, Some(rx), Some(done_tx));
            engine.record_stats = false;
            player.append(EngineSource::new(engine));
            let _ = tx.send(Control::Backend(AudioCommand::Play { handle: u32::MAX as _, sequence: tone_sequence(), repeat: false }));
            std::thread::sleep(Duration::from_millis(1800));
            let _ = tx.send(Control::Shutdown);
            let _ = done_rx.recv_timeout(Duration::from_secs(2));
            drop(player);
            drop(sink);
            note("test tone: finished (3 beeps, 880/1100/1320 Hz)".to_string());
        })
        .map(|_| "started".to_string())
        .unwrap_or_else(|e| format!("error:{e}"))
}

/// 三声哔：每声 300ms，间隔 100ms，带 5ms 淡入淡出（避免爆音），振幅约 0.5
fn tone_sequence() -> Arc<AudioSequence> {
    const RATE: u32 = 22050;
    let events = [(0u64, 880.0f32), (400, 1100.0), (800, 1320.0)]
        .iter()
        .map(|&(time, freq)| {
            let n = (RATE as usize * 300) / 1000;
            let fade = (RATE as usize * 5) / 1000;
            let samples = (0..n)
                .map(|i| {
                    let edge = i.min(n - 1 - i).min(fade) as f32 / fade as f32;
                    ((i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * 16000.0 * edge) as i16
                })
                .collect();
            TimedAudioEvent { time, data: AudioEventData::Wave { channels: 1, sampling_rate: RATE, samples } }
        })
        .collect();
    Arc::new(AudioSequence { duration: 1100, events })
}

/// 发给音频线程的控制消息
enum Control {
    Backend(AudioCommand),
    /// 호스트 볼륨 (0.0~1.0). PCM(효과음)과 MIDI(배경음악)를 분리 조절 —
    /// 사운드폰트 음량과 게임 내장 샘플 음량이 게임마다 달라 밸런스 보정이 필요 (웹버전과 동일).
    SetVolume { pcm: f32, midi: f32 },
    /// 暂停/继续：暂停时输出静音，播放位置原地不动
    SetPaused(bool),
    /// 游戏结束：静音并结束音频线程
    Shutdown,
}

pub struct AudioEngine {
    tx: Sender<Control>,
}

impl AudioEngine {
    pub fn new(soundfont_path: Option<&Path>) -> Self {
        tracing::info!("AudioEngine::new(soundfont: {soundfont_path:?})");
        reset_stats();

        let soundfont = soundfont_path.and_then(|path| match load_soundfont(path) {
            Ok(sf) => {
                tracing::info!("soundfont loaded");
                Some(sf)
            }
            Err(e) => {
                tracing::warn!("Failed to load soundfont {path:?}: {e} - MIDI will be silent");
                None
            }
        });

        with_stats(|st| {
            st.soundfont = match (&soundfont, soundfont_path) {
                (Some(_), _) => "loaded".to_string(),
                (None, Some(p)) => format!("FAILED to load {p:?} (MIDI is silent)"),
                (None, None) => "none given (MIDI is silent)".to_string(),
            }
        });

        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("wie-audio".into())
            .spawn(move || Self::audio_thread(rx, soundfont))
            .unwrap();

        Self { tx }
    }

    fn audio_thread(rx: Receiver<Control>, soundfont: Option<Arc<SoundFont>>) {
        let output = match open_sink() {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("Failed to open audio output: {e} - audio disabled");
                with_stats(|st| st.sink = format!("FAILED: {e}"));
                while rx.recv().is_ok() {}
                return;
            }
        };
        tracing::info!("audio output opened");

        let (done_tx, done_rx) = channel();
        let player = Player::connect_new(output.mixer());
        let mut engine = Engine::new(soundfont.as_ref(), Some(rx), Some(done_tx));
        engine.record_stats = true;
        player.append(EngineSource::new(engine));

        // 引擎收到 Shutdown（或发送端全部释放）后通知这里；然后释放 player 和输出，关闭 AAudio 流
        let _ = done_rx.recv();
        drop(player);
        drop(output);
    }

    /// 停止所有声音并结束音频线程（之后的播放请求会被忽略）
    pub fn shutdown(&self) {
        let _ = self.tx.send(Control::Shutdown);
    }

    /// 볼륨 설정 (0.0~1.0, 0이면 음소거) — PCM(효과음)/MIDI(배경음악) 분리
    pub fn set_volume(&self, pcm: f32, midi: f32) {
        let _ = self.tx.send(Control::SetVolume { pcm, midi });
    }

    /// 暂停或继续所有声音（背景音乐和音效）
    pub fn set_paused(&self, paused: bool) {
        let _ = self.tx.send(Control::SetPaused(paused));
    }

    pub fn sink(&self) -> AudioSink {
        AudioSink { tx: self.tx.clone() }
    }
}

fn load_soundfont(path: &Path) -> anyhow::Result<Arc<SoundFont>> {
    let mut file = File::open(path)?;
    Ok(Arc::new(SoundFont::new(&mut file)?))
}

fn new_synth(soundfont: &Arc<SoundFont>) -> Option<Synthesizer> {
    Synthesizer::new(soundfont, &SynthesizerSettings::new(SAMPLE_RATE as i32)).ok()
}

pub struct AudioSink {
    tx: Sender<Control>,
}

impl wie_backend::AudioSink for AudioSink {
    fn send(&self, command: AudioCommand) {
        if self.tx.send(Control::Backend(command)).is_err() {
            tracing::warn!("Audio worker is unavailable");
        }
    }
}

// ───────────────────────────── 渲染引擎（与设备无关，可离线测试） ─────────────────────────────

fn ms_to_frames(ms: u64) -> u64 {
    ms * SAMPLE_RATE as u64 / 1000
}

/// 序列真正占用的时长（毫秒）：不只是最后一个事件的时刻——最后一个 PCM 事件还要播完它自己的数据。
/// 只有一个 PCM 的 SFX 在后端里时长是 0，按它算会被当成“瞬间结束”而无法循环。
fn effective_duration_ms(sequence: &AudioSequence) -> u64 {
    sequence
        .events
        .iter()
        .map(|event| match &event.data {
            AudioEventData::Wave {
                channels,
                sampling_rate,
                samples,
            } if *channels > 0 && *sampling_rate > 0 => event.time + (samples.len() / *channels as usize) as u64 * 1000 / *sampling_rate as u64,
            _ => event.time,
        })
        .max()
        .unwrap_or(0)
        .max(sequence.duration)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SlotState {
    Free,
    /// 被某个播放占用
    Active(AudioHandle),
    /// 被 Stop：线性淡出后回收（剩余帧数 / 总帧数）
    Fading { left: u32, total: u32 },
    /// 序列自然结束：把释音尾巴渲染完再回收
    Tail { left: u32 },
}

struct SynthSlot {
    synth: Synthesizer,
    state: SlotState,
}

impl SynthSlot {
    fn recycle(&mut self) {
        self.synth.note_off_all(true);
        self.synth.reset();
        self.state = SlotState::Free;
    }
}

struct Playback {
    handle: AudioHandle,
    sequence: Arc<AudioSequence>,
    repeat: bool,
    /// 当前一圈已经走过的帧数
    position: u64,
    duration: u64,
    next_event: usize,
    /// 第一个 MIDI 事件到来时才分配合成器（纯 PCM 的音效不占用）
    slot: Option<usize>,
    /// 用过的 MIDI 通道（位掩码），循环回绕时用来放开延音
    channels: u16,
}

struct PcmVoice {
    owner: AudioHandle,
    sequence: Arc<AudioSequence>,
    event: usize,
    /// 源数据里的位置（帧，带小数）
    position: f64,
    step: f64,
    /// Some：正在淡出（剩余/总帧数）
    fade: Option<(u32, u32)>,
}

struct Engine {
    rx: Option<Receiver<Control>>,
    done: Option<Sender<()>>,
    slots: Vec<SynthSlot>,
    playbacks: Vec<Playback>,
    voices: Vec<PcmVoice>,
    pending: VecDeque<Control>,
    pcm_volume: f32,
    midi_volume: f32,
    /// 游戏自己设置的音量（0.0~1.0），叠加在用户音量上
    game_volume: f32,
    shut: bool,
    /// 诊断：最近 5 秒输出的最大电平
    peak: f32,
    peak_frames: u64,
    /// 是否把计数写进全局诊断（游戏的引擎写；测试音和单元测试的引擎不写）
    record_stats: bool,
    /// 还没并入全局诊断的计数（每秒并入一次）
    pending_frames: u64,
    pending_peak: f32,
    paused: bool,
    // 每块的临时缓冲
    left: Vec<f32>,
    right: Vec<f32>,
    mix_left: Vec<f32>,
    mix_right: Vec<f32>,
}

impl Engine {
    fn new(soundfont: Option<&Arc<SoundFont>>, rx: Option<Receiver<Control>>, done: Option<Sender<()>>) -> Self {
        let slots = soundfont
            .map(|sf| {
                (0..MAX_SYNTHS)
                    .filter_map(|_| {
                        new_synth(sf).map(|synth| SynthSlot {
                            synth,
                            state: SlotState::Free,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Self {
            rx,
            done,
            slots,
            playbacks: Vec::new(),
            voices: Vec::new(),
            pending: VecDeque::new(),
            pcm_volume: 1.0,
            midi_volume: 1.0,
            game_volume: 1.0,
            shut: false,
            peak: 0.0,
            peak_frames: 0,
            record_stats: false,
            pending_frames: 0,
            pending_peak: 0.0,
            paused: false,
            left: vec![0.0; BLOCK_FRAMES],
            right: vec![0.0; BLOCK_FRAMES],
            mix_left: vec![0.0; BLOCK_FRAMES],
            mix_right: vec![0.0; BLOCK_FRAMES],
        }
    }

    #[cfg(test)]
    fn push(&mut self, control: Control) {
        self.pending.push_back(control);
    }

    fn drain_controls(&mut self) {
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(control) => self.pending.push_back(control),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.pending.push_back(Control::Shutdown);
                        break;
                    }
                }
            }
        }

        while let Some(control) = self.pending.pop_front() {
            match control {
                Control::Backend(AudioCommand::Volume { volume }) => {
                    self.game_volume = volume.min(100) as f32 / 100.0;
                }
                Control::Backend(AudioCommand::Play { handle, sequence, repeat }) => {
                    if self.record_stats {
                        let midi = sequence.events.iter().filter(|e| matches!(e.data, AudioEventData::Midi(_))).count();
                        let wave = sequence.events.len() - midi;
                        with_stats(|st| st.play_cmds += 1);
                        note(format!("play handle={handle} events={} (midi={midi} wave={wave}) duration={}ms repeat={repeat}", sequence.events.len(), sequence.duration));
                    }
                    self.stop(handle);
                    self.start(handle, sequence, repeat);
                }
                Control::Backend(AudioCommand::Stop { handle }) => {
                    if self.record_stats {
                        with_stats(|st| st.stop_cmds += 1);
                        note(format!("stop handle={handle}"));
                    }
                    self.stop(handle)
                }
                Control::SetVolume { pcm, midi } => {
                    self.pcm_volume = pcm.clamp(0.0, 1.0);
                    self.midi_volume = midi.clamp(0.0, 1.0);
                }
                Control::SetPaused(paused) => self.paused = paused,
                Control::Shutdown => {
                    self.shut = true;
                    self.playbacks.clear();
                    self.voices.clear();
                    for slot in &mut self.slots {
                        slot.recycle();
                    }
                    if let Some(done) = self.done.take() {
                        let _ = done.send(());
                    }
                }
            }
        }
    }

    fn start(&mut self, handle: AudioHandle, sequence: Arc<AudioSequence>, repeat: bool) {
        let duration = ms_to_frames(effective_duration_ms(&sequence));
        self.playbacks.push(Playback {
            handle,
            sequence,
            repeat,
            position: 0,
            duration,
            next_event: 0,
            slot: None,
            channels: 0,
        });
    }

    /// 停止一个句柄的全部声音：MIDI 淡出，PCM 极短淡出
    fn stop(&mut self, handle: AudioHandle) {
        if let Some(index) = self.playbacks.iter().position(|p| p.handle == handle) {
            let playback = self.playbacks.remove(index);
            if let Some(slot) = playback.slot {
                self.slots[slot].state = SlotState::Fading {
                    left: MIDI_STOP_FADE,
                    total: MIDI_STOP_FADE,
                };
            }
        }

        for voice in self.voices.iter_mut().filter(|v| v.owner == handle && v.fade.is_none()) {
            voice.fade = Some((PCM_STOP_FADE, PCM_STOP_FADE));
        }
    }

    /// 取一个空闲合成器。满了就按“最先结束的先让位”：尾音 → 淡出 → 剩余时间最短的非循环播放。
    fn acquire_slot(&mut self, owner: AudioHandle) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }

        let index = self
            .slots
            .iter()
            .position(|s| s.state == SlotState::Free)
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| match s.state {
                        SlotState::Tail { left } => Some((i, left)),
                        _ => None,
                    })
                    .min_by_key(|(_, left)| *left)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| match s.state {
                        SlotState::Fading { left, .. } => Some((i, left)),
                        _ => None,
                    })
                    .min_by_key(|(_, left)| *left)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                // 只能抢正在播放的：优先非循环、剩余时间最短的
                let victim = self
                    .playbacks
                    .iter()
                    .filter(|p| p.slot.is_some() && p.handle != owner)
                    .min_by_key(|p| (p.repeat, p.duration.saturating_sub(p.position)))?;
                let slot = victim.slot?;
                let victim_handle = victim.handle;
                if let Some(p) = self.playbacks.iter_mut().find(|p| p.handle == victim_handle) {
                    p.slot = None;
                }
                Some(slot)
            })?;

        self.slots[index].recycle();
        self.slots[index].state = SlotState::Active(owner);
        Some(index)
    }

    fn dispatch_midi(&mut self, playback_index: usize, data: &[u8]) {
        let Some(&status) = data.first() else { return };
        if !(0x80..0xf0).contains(&status) {
            return; // sysex 等交给软合成器没有意义
        }

        if self.playbacks[playback_index].slot.is_none() {
            let owner = self.playbacks[playback_index].handle;
            let slot = self.acquire_slot(owner);
            self.playbacks[playback_index].slot = slot;
        }
        let Some(slot) = self.playbacks[playback_index].slot else {
            return;
        };

        if self.record_stats {
            let is_note_on = status & 0xf0 == 0x90 && data.get(2).copied().unwrap_or(0) > 0;
            with_stats(|st| {
                st.midi_events += 1;
                st.note_ons += is_note_on as u64;
            });
        }
        let channel = status & 0x0f;
        self.playbacks[playback_index].channels |= 1 << channel;
        self.slots[slot].synth.process_midi_message(
            channel as i32,
            (status & 0xf0) as i32,
            data.get(1).copied().unwrap_or(0) as i32,
            data.get(2).copied().unwrap_or(0) as i32,
        );
    }

    fn start_voice(&mut self, owner: AudioHandle, sequence: &Arc<AudioSequence>, event: usize) {
        let AudioEventData::Wave {
            channels, sampling_rate, ..
        } = &sequence.events[event].data
        else {
            return;
        };
        if *channels == 0 || *sampling_rate == 0 {
            return;
        }

        if self.record_stats {
            with_stats(|st| st.voices_started += 1);
        }
        if self.voices.len() >= MAX_PCM_VOICES {
            self.voices.remove(0);
        }
        self.voices.push(PcmVoice {
            owner,
            sequence: sequence.clone(),
            event,
            position: 0.0,
            step: *sampling_rate as f64 / SAMPLE_RATE as f64,
            fade: None,
        });
    }

    /// 把所有到点的事件交给合成器 / PCM，然后把时间推进一块。
    fn advance_sequences(&mut self) {
        let mut index = 0;
        while index < self.playbacks.len() {
            // 事件：时刻 <= 当前位置的全部触发（最多晚 1 块 ≈ 1.45ms）
            loop {
                let (sequence, next) = {
                    let p = &self.playbacks[index];
                    (p.sequence.clone(), p.next_event)
                };
                let Some(event) = sequence.events.get(next) else { break };
                if ms_to_frames(event.time) > self.playbacks[index].position {
                    break;
                }

                match &event.data {
                    AudioEventData::Midi(data) => self.dispatch_midi(index, data),
                    AudioEventData::Wave { .. } => {
                        let handle = self.playbacks[index].handle;
                        self.start_voice(handle, &sequence, next);
                    }
                }
                self.playbacks[index].next_event += 1;
            }

            let playback = &mut self.playbacks[index];
            playback.position += BLOCK_FRAMES as u64;

            let finished = playback.next_event >= playback.sequence.events.len() && playback.position >= playback.duration;
            if !finished {
                index += 1;
                continue;
            }

            if playback.repeat && playback.duration != 0 {
                // 按采样数回绕：余数保留，循环周期不漂移
                playback.position -= playback.duration;
                playback.next_event = 0;
                let (slot, channels) = (playback.slot, playback.channels);
                if let Some(slot) = slot {
                    // 放开延音并让还在响的音符进入释音（不是 All Sound Off，避免循环点爆音）
                    for channel in (0..16).filter(|c| channels & (1 << c) != 0) {
                        self.slots[slot].synth.process_midi_message(channel, 0xb0, 64, 0);
                        self.slots[slot].synth.process_midi_message(channel, 0xb0, 123, 0);
                    }
                }
                index += 1;
            } else {
                let playback = self.playbacks.remove(index);
                if let Some(slot) = playback.slot {
                    self.slots[slot].state = SlotState::Tail { left: MIDI_TAIL };
                }
            }
        }
    }

    /// 渲染一块（BLOCK_FRAMES 帧），累加到 mix_left / mix_right
    fn render_block(&mut self) {
        self.mix_left.fill(0.0);
        self.mix_right.fill(0.0);

        let midi_volume = self.midi_volume * self.game_volume;
        for slot in &mut self.slots {
            let (gain_start, gain_end) = match slot.state {
                SlotState::Free => continue,
                SlotState::Active(_) => (1.0, 1.0),
                SlotState::Fading { left, total } => {
                    let end = left.saturating_sub(BLOCK_FRAMES as u32);
                    (left as f32 / total as f32, end as f32 / total as f32)
                }
                SlotState::Tail { .. } => (1.0, 1.0),
            };

            slot.synth.render(&mut self.left, &mut self.right);

            let step = (gain_end - gain_start) / BLOCK_FRAMES as f32;
            for i in 0..BLOCK_FRAMES {
                let gain = (gain_start + step * i as f32) * midi_volume;
                self.mix_left[i] += self.left[i] * gain;
                self.mix_right[i] += self.right[i] * gain;
            }

            slot.state = match slot.state {
                SlotState::Fading { left, total } => {
                    if left <= BLOCK_FRAMES as u32 {
                        slot.recycle();
                        SlotState::Free
                    } else {
                        SlotState::Fading {
                            left: left - BLOCK_FRAMES as u32,
                            total,
                        }
                    }
                }
                SlotState::Tail { left } => {
                    if left <= BLOCK_FRAMES as u32 {
                        slot.recycle();
                        SlotState::Free
                    } else {
                        SlotState::Tail {
                            left: left - BLOCK_FRAMES as u32,
                        }
                    }
                }
                other => other,
            };
        }

        let pcm_volume = self.pcm_volume * self.game_volume;
        self.voices.retain_mut(|voice| {
            let AudioEventData::Wave { channels, samples, .. } = &voice.sequence.events[voice.event].data else {
                return false;
            };
            let channels = *channels as usize;
            let frames = samples.len() / channels;

            for i in 0..BLOCK_FRAMES {
                let base = voice.position as usize;
                if base + 1 >= frames {
                    return false;
                }
                let fraction = (voice.position - base as f64) as f32;
                let sample = |frame: usize, channel: usize| samples[frame * channels + channel.min(channels - 1)] as f32 / 32768.0;
                let l = sample(base, 0) * (1.0 - fraction) + sample(base + 1, 0) * fraction;
                let r = if channels > 1 {
                    sample(base, 1) * (1.0 - fraction) + sample(base + 1, 1) * fraction
                } else {
                    l
                };

                let mut gain = pcm_volume;
                if let Some((left, total)) = voice.fade {
                    let remaining = left.saturating_sub(i as u32);
                    if remaining == 0 {
                        return false;
                    }
                    gain *= remaining as f32 / total as f32;
                }

                self.mix_left[i] += l * gain;
                self.mix_right[i] += r * gain;
                voice.position += voice.step;
            }

            if let Some((left, total)) = voice.fade {
                if left <= BLOCK_FRAMES as u32 {
                    return false;
                }
                voice.fade = Some((left - BLOCK_FRAMES as u32, total));
            }
            true
        });
    }

    /// 向 `out` 写入交错的立体声，长度必须是 BLOCK_FRAMES * 2 的整数倍
    fn render(&mut self, out: &mut [f32]) {
        for chunk in out.chunks_exact_mut(BLOCK_FRAMES * 2) {
            self.drain_controls();

            // 暂停时不推进序列、不渲染：继续后从停下的地方接着放
            if self.shut || self.paused {
                chunk.fill(0.0);
                continue;
            }

            self.advance_sequences();
            self.render_block();

            for i in 0..BLOCK_FRAMES {
                chunk[i * 2] = self.mix_left[i].clamp(-1.0, 1.0);
                chunk[i * 2 + 1] = self.mix_right[i].clamp(-1.0, 1.0);
                let level = chunk[i * 2].abs().max(chunk[i * 2 + 1].abs());
                self.peak = self.peak.max(level);
                self.pending_peak = self.pending_peak.max(level);
            }
            self.peak_frames += BLOCK_FRAMES as u64;
            if self.record_stats {
                self.pending_frames += BLOCK_FRAMES as u64;
                if self.pending_frames >= SAMPLE_RATE as u64 {
                    let (frames, peak) = (self.pending_frames, self.pending_peak);
                    self.pending_frames = 0;
                    self.pending_peak = 0.0;
                    with_stats(|st| {
                        let now = Instant::now();
                        // 第一次并入时已经渲染了 frames 帧：把起点往前推，算速度才不偏
                        let begin = now.checked_sub(Duration::from_secs_f32(frames as f32 / SAMPLE_RATE as f32)).unwrap_or(now);
                        st.first_render.get_or_insert(begin);
                        st.last_render = Some(now);
                        st.frames += frames;
                        st.peak = st.peak.max(peak);
                    });
                }
            }
            if self.peak_frames >= SAMPLE_RATE as u64 * 5 {
                if !self.playbacks.is_empty() || !self.voices.is_empty() {
                    tracing::info!("audio: level peak={:.3} playbacks={} pcm_voices={} midi_vol={} pcm_vol={}", self.peak, self.playbacks.len(), self.voices.len(), self.midi_volume, self.pcm_volume);
                }
                self.peak = 0.0;
                self.peak_frames = 0;
            }
        }
    }
}

/// 把引擎包装成 rodio 的无限立体声源
struct EngineSource {
    engine: Engine,
    buffer: Vec<f32>,
    position: usize,
}

impl EngineSource {
    fn new(engine: Engine) -> Self {
        Self {
            engine,
            buffer: vec![0.0; CHUNK_FRAMES * 2],
            position: CHUNK_FRAMES * 2,
        }
    }
}

impl Iterator for EngineSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.position >= self.buffer.len() {
            self.engine.render(&mut self.buffer);
            self.position = 0;
        }

        let sample = self.buffer[self.position];
        self.position += 1;
        Some(sample)
    }
}

impl Source for EngineSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(2).unwrap()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(SAMPLE_RATE).unwrap()
    }

    fn total_duration(&self) -> Option<core::time::Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use wie_backend::TimedAudioEvent;

    use super::*;

    fn rms(buffer: &[f32]) -> f32 {
        (buffer.iter().map(|x| x * x).sum::<f32>() / buffer.len().max(1) as f32).sqrt()
    }

    fn render_ms(engine: &mut Engine, ms: u64) -> Vec<f32> {
        let frames = (ms_to_frames(ms) as usize).div_ceil(BLOCK_FRAMES) * BLOCK_FRAMES;
        let mut out = vec![0.0; frames * 2];
        engine.render(&mut out);
        out
    }

    fn tone_wave(freq: f32, ms: u64, rate: u32) -> Vec<i16> {
        let n = rate as u64 * ms / 1000;
        (0..n)
            .map(|i| ((i as f32 * freq * std::f32::consts::TAU / rate as f32).sin() * 12000.0) as i16)
            .collect()
    }

    fn wave_sequence(ms: u64, repeat_marker_time: u64) -> Arc<AudioSequence> {
        Arc::new(AudioSequence {
            duration: repeat_marker_time,
            events: vec![TimedAudioEvent {
                time: 0,
                data: AudioEventData::Wave {
                    channels: 1,
                    sampling_rate: 8000,
                    samples: tone_wave(440.0, ms, 8000),
                },
            }],
        })
    }

    fn midi(time: u64, bytes: &[u8]) -> TimedAudioEvent {
        TimedAudioEvent {
            time,
            data: AudioEventData::Midi(bytes.to_vec()),
        }
    }

    fn soundfont() -> Option<Arc<SoundFont>> {
        let path = std::env::var("WIPI_TEST_SF2").ok().or_else(|| {
            ["../../android/app/src/main/assets/GeneralUser-GS.sf2", "assets/GeneralUser-GS.sf2"]
                .iter()
                .find(|p| std::path::Path::new(p).exists())
                .map(|p| p.to_string())
        })?;
        load_soundfont(Path::new(&path)).ok()
    }

    fn play(engine: &mut Engine, handle: AudioHandle, sequence: Arc<AudioSequence>, repeat: bool) {
        engine.push(Control::Backend(AudioCommand::Play { handle, sequence, repeat }));
    }

    fn stop(engine: &mut Engine, handle: AudioHandle) {
        engine.push(Control::Backend(AudioCommand::Stop { handle }));
    }

    #[test]
    fn effective_duration_counts_the_tail_of_a_wave() {
        // 后端把只含一个 PCM 的序列算成 0ms，其实它要响 500ms
        let sequence = wave_sequence(500, 0);
        assert_eq!(effective_duration_ms(&sequence), 500);
    }

    #[test]
    fn overlapping_pcm_effects_play_together_instead_of_queueing() {
        let mut engine = Engine::new(None, None, None);
        play(&mut engine, 1, wave_sequence(400, 0), false);
        play(&mut engine, 2, wave_sequence(400, 0), false);

        let out = render_ms(&mut engine, 100);
        // 两个同相的 12000/32768 正弦同时发声，峰值接近两倍；旧版的队列只会有一个
        let peak = out.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(peak > 0.6, "两路 PCM 应当叠加，峰值 {peak}");
    }

    #[test]
    fn pausing_silences_output_and_keeps_the_position() {
        let mut engine = Engine::new(None, None, None);
        play(&mut engine, 1, wave_sequence(300, 0), false);
        assert!(rms(&render_ms(&mut engine, 100)) > 0.05);

        engine.push(Control::SetPaused(true));
        assert_eq!(rms(&render_ms(&mut engine, 1000)), 0.0);

        // 暂停 1 秒后继续：300ms 的声音还剩约 200ms
        engine.push(Control::SetPaused(false));
        assert!(rms(&render_ms(&mut engine, 100)) > 0.05);
    }

    #[test]
    fn stopping_a_clip_silences_its_pcm_at_once() {
        let mut engine = Engine::new(None, None, None);
        play(&mut engine, 1, wave_sequence(2000, 0), false);
        assert!(rms(&render_ms(&mut engine, 100)) > 0.05);

        stop(&mut engine, 1);
        render_ms(&mut engine, 20); // 淡出 5ms
        let after = render_ms(&mut engine, 200);
        assert!(rms(&after) < 1e-4, "停止后 PCM 应当静音，rms={}", rms(&after));
    }

    #[test]
    fn looping_pcm_effect_loops_by_sample_count_and_stops_cleanly() {
        let mut engine = Engine::new(None, None, None);
        // 200ms 的音，循环；后端给的 duration 是 0（旧版因此根本不会循环）
        play(&mut engine, 1, wave_sequence(200, 0), true);

        let out = render_ms(&mut engine, 1000);
        // 每 200ms 一个起点：检查 5 个周期的头 20ms 都有声音，且每个周期尾部之间没有长时间静音
        let frames = out.len() / 2;
        let loud = |start_ms: u64| rms(&out[ms_to_frames(start_ms) as usize * 2..(ms_to_frames(start_ms + 20) as usize * 2).min(out.len())]);
        for cycle in 0..5 {
            assert!(loud(cycle * 200 + 5) > 0.05, "第 {cycle} 圈开头没有声音");
        }
        assert!(frames >= ms_to_frames(1000) as usize);

        stop(&mut engine, 1);
        render_ms(&mut engine, 20);
        assert!(rms(&render_ms(&mut engine, 500)) < 1e-4, "循环音效停止后必须完全静音");
    }

    #[test]
    fn replaying_a_handle_cuts_the_previous_instance() {
        let mut engine = Engine::new(None, None, None);
        play(&mut engine, 1, wave_sequence(2000, 0), false);
        render_ms(&mut engine, 50);
        play(&mut engine, 1, wave_sequence(60, 0), false);
        // 新的一段 60ms 要先播完，再量“上一次有没有被叠着继续响”
        render_ms(&mut engine, 80);
        let tail = render_ms(&mut engine, 300);
        assert!(rms(&tail) < 1e-4, "重播应当替换上一次，而不是叠加");
    }

    #[test]
    fn test_tone_is_three_audible_beeps_that_end() {
        let mut engine = Engine::new(None, None, None);
        play(&mut engine, 7, tone_sequence(), false);
        let out = render_ms(&mut engine, 1500);
        let at = |ms: u64| rms(&out[ms_to_frames(ms) as usize * 2..ms_to_frames(ms + 20) as usize * 2]);
        for beat in 0..3 {
            assert!(at(beat * 400 + 100) > 0.1, "第 {beat} 声哔没有响");
        }
        // 哔与哔之间的空隙是静音的，整段结束后也是静音
        assert!(at(340) < 1e-3, "空隙应当静音");
        assert!(at(1300) < 1e-3, "结束后应当静音");
        let peak = out.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!((0.3..0.7).contains(&peak), "振幅应当适中，峰值 {peak}");
    }

    #[test]
    fn diag_report_has_the_sections_the_log_needs() {
        reset_stats();
        with_stats(|st| st.sink = "ok rate=48000 ch=2".to_string());
        note("play handle=1 events=7".to_string());
        let r = diag_report();
        for key in ["sink: ok rate=48000", "soundfont:", "stream_errors=0", "play_cmds=0", "rendered=0.0s", "play handle=1 events=7"] {
            assert!(r.contains(key), "诊断里缺少 {key}：\n{r}");
        }
    }

    #[test]
    fn volume_is_applied_to_pcm_independently() {
        let mut engine = Engine::new(None, None, None);
        engine.push(Control::SetVolume { pcm: 0.0, midi: 1.0 });
        play(&mut engine, 1, wave_sequence(300, 0), false);
        assert!(rms(&render_ms(&mut engine, 100)) < 1e-6);
    }

    #[test]
    fn sfx_stop_does_not_cut_the_background_music_on_the_same_channel() {
        let Some(sf) = soundfont() else {
            eprintln!("skipped: no soundfont (set WIPI_TEST_SF2)");
            return;
        };
        let mut engine = Engine::new(Some(&sf), None, None);

        // BGM：通道 0 上一个长音（管风琴，持续 4 秒）
        let bgm = Arc::new(AudioSequence {
            duration: 4000,
            events: vec![midi(0, &[0xc0, 19]), midi(0, &[0x90, 60, 100]), midi(4000, &[0x80, 60, 0])],
        });
        // SFX：同样用通道 0，换成别的音色，响一下
        let sfx = Arc::new(AudioSequence {
            duration: 120,
            events: vec![midi(0, &[0xc0, 56]), midi(0, &[0x90, 84, 110]), midi(100, &[0x80, 84, 0])],
        });

        play(&mut engine, 1, bgm, false);
        let before = render_ms(&mut engine, 300);
        let bgm_level = rms(&before[before.len() / 2..]);
        assert!(bgm_level > 0.01, "BGM 应当在响，rms={bgm_level}");

        play(&mut engine, 2, sfx, false);
        render_ms(&mut engine, 200);
        stop(&mut engine, 2);
        render_ms(&mut engine, 300);

        let after = render_ms(&mut engine, 300);
        let after_level = rms(&after);
        assert!(
            after_level > bgm_level * 0.4,
            "SFX 停止后 BGM 不应被切断：之前 {bgm_level}，之后 {after_level}"
        );
    }

    #[test]
    fn stopping_midi_fades_out_without_a_long_tail() {
        let Some(sf) = soundfont() else {
            eprintln!("skipped: no soundfont (set WIPI_TEST_SF2)");
            return;
        };
        let mut engine = Engine::new(Some(&sf), None, None);
        let bgm = Arc::new(AudioSequence {
            duration: 5000,
            events: vec![midi(0, &[0xc0, 19]), midi(0, &[0x90, 60, 100]), midi(5000, &[0x80, 60, 0])],
        });
        play(&mut engine, 1, bgm, true);
        assert!(rms(&render_ms(&mut engine, 300)) > 0.01);

        stop(&mut engine, 1);
        render_ms(&mut engine, 150);
        assert!(rms(&render_ms(&mut engine, 300)) < 1e-4, "MIDI 淡出后应当完全静音");
    }

    #[test]
    fn repeating_midi_keeps_a_steady_period() {
        let Some(sf) = soundfont() else {
            eprintln!("skipped: no soundfont (set WIPI_TEST_SF2)");
            return;
        };
        let mut engine = Engine::new(Some(&sf), None, None);
        // 每 250ms 一个短促的打击音，循环
        let beat = Arc::new(AudioSequence {
            duration: 250,
            events: vec![midi(0, &[0x99, 38, 120]), midi(40, &[0x89, 38, 0])],
        });
        play(&mut engine, 1, beat, true);

        let out = render_ms(&mut engine, 2000);
        let at = |ms: u64| rms(&out[ms_to_frames(ms) as usize * 2..ms_to_frames(ms + 15) as usize * 2]);
        for beat in 0..8 {
            assert!(at(beat * 250 + 2) > 0.005, "第 {beat} 拍缺失");
        }
    }

    #[test]
    fn a_full_pool_steals_the_playback_that_ends_first() {
        let Some(sf) = soundfont() else {
            eprintln!("skipped: no soundfont (set WIPI_TEST_SF2)");
            return;
        };
        let mut engine = Engine::new(Some(&sf), None, None);
        let long = Arc::new(AudioSequence {
            duration: 10000,
            events: vec![midi(0, &[0x90, 60, 100]), midi(10000, &[0x80, 60, 0])],
        });
        play(&mut engine, 100, long, true); // BGM，循环
        for h in 1..=MAX_SYNTHS as u32 {
            let short = Arc::new(AudioSequence {
                duration: 500,
                events: vec![midi(0, &[0x90, 72, 100]), midi(500, &[0x80, 72, 0])],
            });
            play(&mut engine, h, short, false);
        }
        render_ms(&mut engine, 100);
        // 循环的 BGM 不能被短音效顶掉
        assert!(engine.playbacks.iter().any(|p| p.handle == 100 && p.slot.is_some()));
    }
}
