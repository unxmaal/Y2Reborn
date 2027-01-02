//! The SD card's write window. The platform knows one for all of Reborn, so its writers are counted
//! here (`SdWrite`); for a job of minutes a thread of its own renews it (`SdWindow`).
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A window lasts 60 s.
const RENEW: Duration = Duration::from_secs(20);
const RENEW_AGAIN: Duration = Duration::from_secs(5);

pub type Ask = fn(bool) -> Result<(), String>;

/// How many write now, for each `Ask`: the player has one, every test its own.
static WRITERS: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());

/// Held while the platform is asked: an opening must not be overtaken by another's end.
fn writers() -> MutexGuard<'static, BTreeMap<usize, usize>> {
    WRITERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One writer's share of the window; the last one dropped ends it.
pub struct SdWrite(Ask);

impl SdWrite {
    pub fn open(ask: Ask) -> Result<Self, String> {
        let mut writers = writers();
        ask(true)?;
        *writers.entry(ask as usize).or_default() += 1;
        Ok(Self(ask))
    }
    /// A window ends by itself after 60 s.
    pub fn renew(&self) -> Result<(), String> {
        (self.0)(true)
    }
}

impl Drop for SdWrite {
    fn drop(&mut self) {
        let mut writers = writers();
        let Some(left) = writers.get_mut(&(self.0 as usize)) else {
            return;
        };
        *left -= 1;
        if *left == 0 {
            let _ = (self.0)(false);
        }
    }
}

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
                let write = match SdWrite::open(ask) {
                    Ok(write) => write,
                    Err(why) => {
                        let _ = tell.send(Err(why));
                        return;
                    }
                };
                let _ = tell.send(Ok(()));
                let mut wait = every;
                while dropped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    // Refused: soon again, while the last one still holds.
                    wait = if write.renew().is_ok() {
                        every
                    } else {
                        RENEW_AGAIN
                    };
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    static ASKED: Mutex<Vec<bool>> = Mutex::new(Vec::new());
    fn note(open: bool) -> Result<(), String> {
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
    fn the_window_closes_with_the_last_writer_whatever_their_order() {
        static OPEN: Mutex<Vec<bool>> = Mutex::new(Vec::new());
        fn card(open: bool) -> Result<(), String> {
            OPEN.lock().unwrap().push(open);
            Ok(())
        }
        let is_open = || *OPEN.lock().unwrap().last().unwrap();
        let first = SdWrite::open(card).unwrap();
        let second = SdWrite::open(card).unwrap();
        drop(first);
        assert!(is_open(), "the second still writes");
        second.renew().unwrap();
        // A job of minutes beside a short one.
        let long = SdWindow::renewed_every(card, Duration::from_secs(60)).unwrap();
        until(|| long.answer().is_some());
        drop(second);
        assert!(is_open(), "the long one still writes");
        let third = SdWrite::open(card).unwrap();
        drop(long);
        std::thread::sleep(Duration::from_millis(50));
        assert!(is_open(), "the third still writes");
        drop(third);
        assert!(!is_open());
        let closed = OPEN.lock().unwrap().iter().filter(|o| !**o).count();
        assert_eq!(closed, 1);
    }

    #[test]
    fn a_refused_window_is_nobodys() {
        static CLOSED: AtomicUsize = AtomicUsize::new(0);
        fn refuses(open: bool) -> Result<(), String> {
            CLOSED.fetch_add(usize::from(!open), Ordering::SeqCst);
            Err("damaged".into())
        }
        assert!(SdWrite::open(refuses).is_err());
        assert_eq!(CLOSED.load(Ordering::SeqCst), 0);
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
