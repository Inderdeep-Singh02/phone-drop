//! Keeps the laptop from going to sleep while something large is on its way, in either direction. The screen
//! may go dark, and closing the lid still works. Once nothing moves any more, nothing is left of it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, HttpBody};
use futures_util::StreamExt;
use tokio::time::{Instant, sleep_until};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::core::{Result, w};

/// Smaller things are there before a laptop could fall asleep.
const LARGE: u64 = 1 << 20;
/// How long after the last bytes. A phone that stops halfway doesn't keep the laptop on.
const LINGER: Duration = Duration::from_secs(30);

/// What Windows is asked for, for as long as this is kept.
struct Request(HANDLE);

unsafe impl Send for Request {}

impl Request {
    fn new() -> Result<Self> {
        let reason = REASON_CONTEXT_0 {
            SimpleReasonString: windows::core::PWSTR(w!("Something is on its way between a phone and this computer").0 as _),
        };
        let reason = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: reason };
        let request = Self(unsafe { PowerCreateRequest(&reason)? });
        unsafe { PowerSetRequest(request.0, PowerRequestSystemRequired)? };
        Ok(request)
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) }; // which takes it back
    }
}

#[derive(Clone)]
pub struct Awake {
    linger: Duration,
    /// When bytes last moved. None while the laptop may sleep.
    moved: Arc<Mutex<Option<Instant>>>,
}

impl Default for Awake {
    fn default() -> Self {
        Self { linger: LINGER, moved: Default::default() }
    }
}

impl Awake {
    fn bytes_moved(&self) {
        if self.moved.lock().unwrap().replace(Instant::now()).is_some() {
            return; // already awake
        }
        let me = self.clone();
        tokio::spawn(async move {
            let _request = Request::new().inspect_err(|error| crate::journal::log(format!("could not stay awake: {error}")));
            loop {
                let last = me.moved.lock().unwrap().unwrap_or_else(Instant::now);
                sleep_until(last + me.linger).await;
                let mut moved = me.moved.lock().unwrap();
                if moved.is_none_or(|last| last.elapsed() >= me.linger) {
                    *moved = None;
                    return;
                }
            }
        });
    }

    /// The same body, but the laptop stays awake while it moves.
    pub fn during(&self, body: Body) -> Body {
        if body.size_hint().upper().is_some_and(|size| size <= LARGE) {
            return body;
        }
        let (me, mut size) = (self.clone(), 0);
        Body::from_stream(body.into_data_stream().inspect(move |part| {
            size += part.as_ref().map_or(0, |part| part.len() as u64);
            if size > LARGE {
                me.bytes_moved();
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use futures_util::stream;
    use tokio::time::sleep;
    use windows::Win32::System::Power::{CallNtPowerInformation, ES_SYSTEM_REQUIRED, SystemExecutionState};

    /// What Windows itself says: whether anything on this computer keeps it from sleeping.
    fn kept_awake() -> bool {
        let mut state = 0u32;
        let place = &mut state as *mut u32 as *mut _;
        assert!(unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some(place), 4) }.is_ok());
        state & ES_SYSTEM_REQUIRED.0 != 0
    }

    #[tokio::test]
    async fn awake_only_while_bytes_move() {
        let awake = Awake { linger: Duration::from_millis(300), ..Default::default() };
        let is_on = || awake.moved.lock().unwrap().is_some();
        let already = kept_awake(); // by a film, for example
        let of = |parts: usize| {
            Body::from_stream(stream::iter((0..parts).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![0; 1 << 18])))))
        };

        assert_eq!(axum::body::to_bytes(awake.during(of(4)), usize::MAX).await.unwrap().len(), 1 << 20);
        assert_eq!(awake.during(Body::from("text")).size_hint().exact(), Some(4), "left as it is");
        sleep(Duration::from_millis(50)).await;
        assert!(!is_on() && kept_awake() == already, "small things don't count");

        // It goes on for much longer than it lingers, and then the phone just stops.
        let mut slow = awake.during(of(40)).into_data_stream();
        for part in 0..20 {
            slow.next().await.unwrap().unwrap();
            sleep(Duration::from_millis(50)).await;
            assert_eq!(is_on(), part >= 4);
            assert!(part < 4 || kept_awake());
        }
        sleep(Duration::from_millis(500)).await;
        assert!(!is_on() && kept_awake() == already, "nothing is left over");

        // It goes on after all.
        slow.next().await.unwrap().unwrap();
        sleep(Duration::from_millis(50)).await;
        assert!(is_on() && kept_awake());
        drop(slow);
        sleep(Duration::from_millis(500)).await;
        assert!(!is_on() && kept_awake() == already);
    }
}
