//! The media viewer on real WebKit: a file that macOS plays opens, one that it cannot play fails, and a player dropped
//! while its file loads is gone. WebKit needs the main thread, so this is a plain program (`harness = false`): it runs
//! the main run loop itself, and a panic fails it.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::plays_what_it_can();
    mac::fails_on_what_it_cannot_play();
    mac::dropped_while_loading();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use desktop_host::browser::Bounds;
    use desktop_host::media::{
        CHUNK, MediaError, MediaSource, MediaViewer, ParentView, Spawn, live_controllers,
    };
    use futures::FutureExt as _;
    use futures::executor::LocalPool;
    use futures::future::RemoteHandle;
    use futures::task::LocalSpawnExt as _;
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly as _};
    use objc2_app_kit::{NSApplication, NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSSize};

    const LIMIT: Duration = Duration::from_secs(20);
    const BOUNDS: Bounds = Bounds {
        left: 0,
        top: 0,
        right: 400,
        bottom: 300,
    };

    /// A file in memory, noting each read.
    struct Memory {
        bytes: Vec<u8>,
        reads: Mutex<Vec<(u64, usize)>>,
    }

    impl Memory {
        fn new(bytes: Vec<u8>) -> Arc<Self> {
            Arc::new(Self {
                bytes,
                reads: Mutex::default(),
            })
        }
    }

    impl MediaSource for Memory {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn content_type(&self) -> &str {
            "audio/wav"
        }

        fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
            self.reads.lock().unwrap().push((offset, len));
            let start = usize::try_from(offset).unwrap();
            let end = (start + len).min(self.bytes.len());
            Ok(self.bytes.get(start..end).unwrap_or_default().to_vec())
        }
    }

    /// `seconds` of 8 kHz mono 16-bit silence.
    fn silence(seconds: u32) -> Vec<u8> {
        let (rate, block) = (8_000u32, 2u16);
        let data = rate * seconds * u32::from(block);
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
        wav.extend_from_slice(&block.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        wav.resize(wav.len() + data as usize, 0);
        wav
    }

    /// A window nobody sees, and the main thread's run loop with the app's tasks on it.
    struct Ui {
        window: Retained<NSWindow>,
        pool: LocalPool,
    }

    impl Ui {
        fn new() -> Self {
            let mtm = MainThreadMarker::new().expect("the main thread");
            let _ = NSApplication::sharedApplication(mtm);
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
            // SAFETY: a plain window, made and kept on the main thread, which closing does not free a second time.
            let window = unsafe {
                let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    frame,
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                );
                window.setReleasedWhenClosed(false);
                window
            };
            window.setAlphaValue(0.0);
            window.orderFrontRegardless();
            Self {
                window,
                pool: LocalPool::new(),
            }
        }

        /// Starts to open `source`. Dropping the handle is what the app does when it stops waiting.
        fn open(&self, source: Arc<Memory>) -> RemoteHandle<Result<MediaViewer, MediaError>> {
            let view = self.window.contentView().expect("a content view");
            // SAFETY: the live window's own content view.
            let parent = unsafe { ParentView::new(NonNull::from(&*view).cast()) }.unwrap();
            let spawner = self.pool.spawner();
            let spawn: Spawn = Rc::new(move |task| {
                let _ = spawner.spawn_local(task);
            });
            self.pool
                .spawner()
                .spawn_local_with_handle(async move {
                    MediaViewer::open(parent, BOUNDS, source, false, Path::new(""), spawn).await
                })
                .unwrap()
        }

        /// Runs the app for a moment.
        fn turn(&mut self) {
            self.pool.run_until_stalled();
            let soon = NSDate::dateWithTimeIntervalSinceNow(0.01);
            // SAFETY: Foundation's own mode, on the main thread's loop.
            unsafe {
                NSRunLoop::currentRunLoop().runMode_beforeDate(NSDefaultRunLoopMode, &soon);
            }
        }

        fn settle(&mut self, time: Duration) {
            let start = Instant::now();
            while start.elapsed() < time {
                self.turn();
            }
        }

        fn wait(
            &mut self,
            mut opening: RemoteHandle<Result<MediaViewer, MediaError>>,
        ) -> Result<MediaViewer, MediaError> {
            let start = Instant::now();
            loop {
                self.turn();
                if let Some(opened) = (&mut opening).now_or_never() {
                    return opened;
                }
                assert!(start.elapsed() < LIMIT, "no answer from the player");
            }
        }
    }

    pub fn plays_what_it_can() {
        let mut ui = Ui::new();
        let source = Memory::new(silence(40));
        let opening = ui.open(source.clone());
        let viewer = ui.wait(opening).expect("the file can play");
        assert_eq!(live_controllers(), 1, "an open player is counted");
        for &(offset, len) in source.reads.lock().unwrap().iter() {
            assert!(
                (1..=CHUNK).contains(&len),
                "a read of {len} bytes at {offset}"
            );
        }
        viewer.close();
        assert_eq!(live_controllers(), 0, "a closed player isn't counted");
        ui.settle(Duration::from_millis(500));
    }

    pub fn fails_on_what_it_cannot_play() {
        let mut ui = Ui::new();
        let opening = ui.open(Memory::new(b"not a sound at all. ".repeat(1000)));
        assert!(matches!(ui.wait(opening), Err(MediaError::Page)));
        assert_eq!(live_controllers(), 0, "a player that failed isn't counted");
    }

    /// WebKit raises an exception when a request it stopped is answered, which would end this program.
    pub fn dropped_while_loading() {
        let mut ui = Ui::new();
        let source = Memory::new(silence(40));
        let opening = ui.open(source.clone());
        let start = Instant::now();
        while source.reads.lock().unwrap().is_empty() {
            assert!(start.elapsed() < LIMIT, "the file is never read");
            ui.turn();
        }
        drop(opening);
        ui.settle(Duration::from_secs(1));
        assert_eq!(live_controllers(), 0, "a dropped player isn't counted");
    }
}
