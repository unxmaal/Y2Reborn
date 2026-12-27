//! The SD card's write window for a job of minutes: opened, renewed and closed by a thread of its own.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

/// A window lasts 60 s.
const RENEW: Duration = Duration::from_secs(20);
const RENEW_AGAIN: Duration = Duration::from_secs(5);

static HOLDERS: AtomicUsize = AtomicUsize::new(0);

/// Somebody else's end of writing must not close the card under this job.
pub(crate) fn held() -> bool {
    HOLDERS.load(Ordering::SeqCst) > 0
}

pub type Ask = fn(bool) -> Result<(), String>;

/// Closes when dropped, without waiting for it.
pub struct SdWindow {
    opened: Receiver<Result<(), String>>,
    _open: Sender<()>,
}

impl SdWindow {
    pub fn open(ask: Ask) -> std::io::Result<Self> {
        Self::renewed_every(ask, RENEW)
    }

    fn renewed_every(ask: Ask, every: Duration) -> std::io::Result<Self> {
        let (tell, opened) = channel();
        let (open, dropped) = channel::<()>();
        std::thread::Builder::new()
            .name("sd-window".into())
            .spawn(move || {
                HOLDERS.fetch_add(1, Ordering::SeqCst);
                let first = ask(true);
                let good = first.is_ok();
                let _ = tell.send(first);
                let mut wait = every;
                while good && dropped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    // Refused: soon again, while the last one still holds.
                    wait = if ask(true).is_ok() {
                        every
                    } else {
                        RENEW_AGAIN
                    };
                }
                HOLDERS.fetch_sub(1, Ordering::SeqCst);
                if good {
                    let _ = ask(false);
                }
            })?;
        Ok(Self {
            opened,
            _open: open,
        })
    }

    /// The answer to the opening, once; `None` while there is none.
    pub fn answer(&self) -> Option<Result<(), String>> {
        match self.opened.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("no answer".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    static ASKED: Mutex<Vec<bool>> = Mutex::new(Vec::new());
    fn note(open: bool) -> Result<(), String> {
        assert_eq!(held(), open, "held exactly until the last word");
        ASKED.lock().unwrap().push(open);
        Ok(())
    }
    fn until(done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "{:?}", ASKED.lock().unwrap());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_window_is_renewed_and_then_closed_once() {
        let window = SdWindow::renewed_every(note, Duration::from_millis(5)).unwrap();
        until(|| ASKED.lock().unwrap().len() >= 3);
        assert_eq!(window.answer(), Some(Ok(())));
        drop(window);
        until(|| ASKED.lock().unwrap().last() == Some(&false));
        std::thread::sleep(Duration::from_millis(30));
        let asked = ASKED.lock().unwrap();
        assert_eq!(asked.iter().filter(|open| !**open).count(), 1);
        assert_eq!(asked.last(), Some(&false));
    }
}
