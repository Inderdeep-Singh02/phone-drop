//! Who may come in, and for how long. Everybody on an approved network can connect, also without being
//! linked.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::serve::Listener;
use axum::{Extension, Router};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;

use crate::server::Caller;

/// Connections at a time from one address. A browser uses six, and the Shortcut one.
const EACH: usize = 32;
const TOGETHER: usize = 128;
/// How long a connection may do nothing, or take to say what it wants. What it sends or gets then takes as
/// long as it takes.
const PATIENCE: Duration = Duration::from_secs(60);

pub async fn serve<L: Listener<Addr = SocketAddr>>(mut door: L, side: Router) {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(PATIENCE);
    let seats = Arc::new(Seats::default());
    loop {
        let (line, from) = door.accept().await;
        let Some(seat) = seats.take(from.ip()) else { continue };
        let side = TowerToHyperService::new(side.clone().layer(Extension(ConnectInfo(Caller(from.ip())))));
        let served = http.serve_connection(TokioIo::new(line), side);
        tokio::spawn(async move {
            let _ = served.await;
            drop(seat);
        });
    }
}

// ---------------------------------------------------------------- how many at a time

#[derive(Default)]
struct Seats(Mutex<HashMap<IpAddr, usize>>);

struct Seat {
    seats: Arc<Seats>,
    address: IpAddr,
}

impl Seats {
    fn take(self: &Arc<Self>, address: IpAddr) -> Option<Seat> {
        let mut taken = self.0.lock().unwrap();
        let from_there = taken.get(&address).copied().unwrap_or(0);
        if from_there >= EACH || taken.values().sum::<usize>() >= TOGETHER {
            return None;
        }
        taken.insert(address, from_there + 1);
        Some(Seat { seats: self.clone(), address })
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut taken = self.seats.0.lock().unwrap();
        if let Some(count) = taken.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                taken.remove(&self.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_takes_all_the_room() {
        let seats = Arc::new(Seats::default());
        let address = |last| IpAddr::from([192, 168, 0, last]);
        let mut first: Vec<_> = (0..EACH).map(|_| seats.take(address(1)).unwrap()).collect();
        assert!(seats.take(address(1)).is_none());
        let others: Vec<_> = (0..TOGETHER - EACH).map(|at| seats.take(address(2 + (at / EACH) as u8)).unwrap()).collect();
        assert!(seats.take(address(9)).is_none(), "full");
        first.pop();
        assert!(seats.take(address(9)).is_some());
        drop((first, others));
        assert!(seats.0.lock().unwrap().is_empty());
    }
}
