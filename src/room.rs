//! Space on the disk that was promised to uploads. Without this, several large ones at a time would each see
//! the same free space and fill the disk together.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Default)]
pub struct Room(Arc<AtomicU64>);

/// Room for one upload, until this is dropped.
pub struct Kept {
    all: Arc<AtomicU64>,
    left: u64,
}

impl Room {
    /// None if `free` isn't enough for this much, next to what the others were promised.
    pub fn keep(&self, size: u64, free: u64) -> Option<Kept> {
        let more = |promised: u64| promised.checked_add(size).filter(|all| *all <= free);
        self.0.try_update(Relaxed, Relaxed, more).ok()?;
        Some(Kept { all: self.0.clone(), left: size })
    }
}

impl Kept {
    /// This much is on the disk now, so it isn't free any more.
    pub fn used(&mut self, size: usize) {
        let size = self.left.min(size as u64);
        self.left -= size;
        self.all.fetch_sub(size, Relaxed);
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.all.fetch_sub(self.left, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_space_is_promised_once() {
        let room = Room::default();
        let mut first = room.keep(60, 100).unwrap();
        assert!(room.keep(41, 100).is_none());
        let second = room.keep(40, 100).unwrap();
        assert!(room.keep(1, 100).is_none());
        first.used(50); // now Windows says that there is less
        assert!(room.keep(1, 50).is_none());
        drop(second);
        assert!(room.keep(40, 50).is_some());
        first.used(500);
        drop(first);
        assert_eq!(room.0.load(Relaxed), 0);
        assert!(room.keep(u64::MAX, 100).is_none() && room.keep(0, 0).is_some());
    }
}
