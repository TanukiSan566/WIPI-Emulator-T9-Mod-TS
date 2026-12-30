use std::time::{Duration, Instant};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use wie_backend::{Screen, canvas::Image};
use wie_util::Result;

#[derive(Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    /// RGBA, row-major
    pub pixels: Vec<u8>,
}

/// Screen that keeps the latest painted frame in memory. The Android UI (or
/// the headless test harness) pulls frames out with `take_frame`.
pub struct CaptureScreen {
    width: u32,
    height: u32,
    frame: Mutex<Option<CapturedFrame>>,
    dirty: AtomicBool,
    redraw_requested: AtomicBool,
    /// Frames painted so far, for the host's frame rate display.
    frame_count: AtomicU64,
    /// 帧率上限（0 = 不限）和游戏速度百分比
    frame_limit: AtomicU64,
    speed_percent: AtomicU64,
    /// 下一帧最早可以显示的时间
    next_frame: Mutex<Option<Instant>>,
    throttled_us: AtomicU64,
}

impl CaptureScreen {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            frame: Mutex::new(None),
            dirty: AtomicBool::new(false),
            redraw_requested: AtomicBool::new(false),
            frame_count: AtomicU64::new(0),
            frame_limit: AtomicU64::new(0),
            speed_percent: AtomicU64::new(100),
            next_frame: Mutex::new(None),
            throttled_us: AtomicU64::new(0),
        }
    }

    /// Returns the latest frame if a new one was painted since the last call.
    pub fn take_frame(&self) -> Option<CapturedFrame> {
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return None;
        }
        // 복제하지 않고 버퍼를 통째로 넘긴다 (dirty가 다시 서기 전까지 아무도 읽지 않음)
        self.frame.lock().unwrap().take()
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_count.load(Ordering::Relaxed)
    }

    pub fn set_frame_limit(&self, fps: u32) {
        self.frame_limit.store(fps as u64, Ordering::Relaxed);
    }

    pub fn set_speed_percent(&self, percent: u64) {
        self.speed_percent.store(percent, Ordering::Relaxed);
    }

    pub fn is_limited(&self) -> bool {
        self.frame_limit.load(Ordering::Relaxed) != 0
    }

    pub fn take_throttled(&self) -> Duration {
        Duration::from_micros(self.throttled_us.swap(0, Ordering::Relaxed))
    }

    /// 在模拟器线程上等到下一帧的时间点。游戏按帧推进逻辑时，这样才能真正降速。
    fn throttle(&self) {
        let limit = self.frame_limit.load(Ordering::Relaxed);
        if limit == 0 {
            return;
        }
        let scaled = limit * self.speed_percent.load(Ordering::Relaxed).max(10);
        let interval = Duration::from_micros(100_000_000 / scaled).min(Duration::from_millis(500));

        let mut next = self.next_frame.lock().unwrap();
        let mut now = Instant::now();
        if let Some(due) = *next
            && due > now
        {
            let wait = (due - now).min(interval);
            std::thread::sleep(wait);
            self.throttled_us.fetch_add(wait.as_micros() as u64, Ordering::Relaxed);
            now = due;
        }
        *next = Some(now + interval);
    }

    pub fn take_redraw_request(&self) -> bool {
        self.redraw_requested.swap(false, Ordering::SeqCst)
    }
}

impl Screen for CaptureScreen {
    fn resize(&self, width: u32, height: u32) -> Result<()> {
        // 모바일 화면은 고정 크기 프레임 캡처라 게임의 리사이즈 요청은 적용하지 않는다.
        tracing::debug!("screen resize request ignored: {width}x{height}");
        Ok(())
    }

    fn request_redraw(&self) -> Result<()> {
        self.redraw_requested.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn paint(&self, image: &dyn Image) {
        self.throttle();

        let mut pixels = Vec::with_capacity(image.width() as usize * image.height() as usize * 4);
        for c in image.colors() {
            pixels.extend_from_slice(&[c.r, c.g, c.b, c.a]);
        }

        *self.frame.lock().unwrap() = Some(CapturedFrame {
            width: image.width(),
            height: image.height(),
            pixels,
        });
        self.dirty.store(true, Ordering::SeqCst);
        self.frame_count.fetch_add(1, Ordering::Relaxed);
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }
}
