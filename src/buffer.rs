//! Memory for masks, which can be used again. New memory from the system can
//! take longer to get than a mask to draw.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, PoisonError};

/// The system is fast enough for fewer numbers than this.
const LEAST: usize = 1 << 14;

/// For how many pictures memory is kept that nobody asks for.
const PATIENCE: u64 = 24;

/// Memory that is not in use at the moment.
#[derive(Debug, Default)]
pub(crate) struct Pool {
    bytes: Mutex<Spare<u8>>,
    words: Mutex<Spare<u16>>,
}

/// Memory for numbers of one kind.
#[derive(Debug, Default)]
pub(crate) struct Spare<T> {
    /// The number of the picture.
    now: u64,
    /// Each with the picture in which it was given back.
    pieces: Vec<(Vec<T>, u64)>,
}

/// What a buffer can hold.
pub(crate) trait Number: Copy + Default + PartialEq + 'static {
    fn spare(pool: &Pool) -> &Mutex<Spare<Self>>;
}

impl Number for u8 {
    fn spare(pool: &Pool) -> &Mutex<Spare<Self>> {
        &pool.bytes
    }
}

impl Number for u16 {
    fn spare(pool: &Pool) -> &Mutex<Spare<Self>> {
        &pool.words
    }
}

impl Pool {
    fn change<T: Number, R>(&self, action: impl FnOnce(&mut Spare<T>) -> R) -> R {
        let spare = T::spare(self).lock();
        action(&mut spare.unwrap_or_else(PoisonError::into_inner))
    }

    fn take<T: Number>(&self, size: usize) -> Vec<T> {
        if size < LEAST {
            return Vec::with_capacity(size);
        }
        let old = self.change(|spare: &mut Spare<T>| {
            let rooms = spare.pieces.iter().map(|(piece, _)| piece.capacity());
            let fitting = rooms.enumerate().filter(|(_, room)| *room >= size);
            let (best, _) = fitting.min_by_key(|(_, room)| *room)?;
            Some(spare.pieces.swap_remove(best).0)
        });
        // The next one may be larger.
        old.unwrap_or_else(|| Vec::with_capacity(size.next_power_of_two()))
    }

    fn give<T: Number>(&self, mut piece: Vec<T>) {
        if piece.capacity() >= LEAST {
            piece.clear();
            self.change(|spare| spare.pieces.push((piece, spare.now)));
        }
    }

    /// Starts with the next picture, and lets go of what was not needed for a
    /// while.
    pub(crate) fn next(&self) {
        self.change(Spare::<u8>::next);
        self.change(Spare::<u16>::next);
    }
}

impl<T> Spare<T> {
    fn next(&mut self) {
        self.now += 1;
        let now = self.now;
        self.pieces.retain(|(_, since)| now - since <= PATIENCE);
    }
}

/// Numbers that give their memory back to a pool, if they are from one.
#[derive(Debug, Default)]
pub(crate) struct Buffer<T: Number> {
    data: Vec<T>,
    pool: Option<Arc<Pool>>,
}

impl<T: Number> Buffer<T> {
    /// An empty one with enough room for some numbers.
    pub(crate) fn new(size: usize, pool: Option<&Arc<Pool>>) -> Self {
        Self {
            data: pool.map_or_else(|| Vec::with_capacity(size), |pool| pool.take(size)),
            pool: pool.cloned(),
        }
    }

    pub(crate) fn zeros(size: usize, pool: Option<&Arc<Pool>>) -> Self {
        let mut buffer = Self::new(size, pool);
        buffer.data.resize(size, T::default());
        buffer
    }

    pub(crate) fn pool(&self) -> Option<&Arc<Pool>> {
        self.pool.as_ref()
    }

    pub(crate) fn extend(&mut self, other: &[T]) {
        self.data.extend_from_slice(other);
    }

    /// Adds a copy of its own last numbers.
    pub(crate) fn repeat(&mut self, count: usize) {
        self.data.extend_from_within(self.data.len() - count..);
    }
}

impl<T: Number> Drop for Buffer<T> {
    fn drop(&mut self) {
        if let Some(pool) = &self.pool {
            pool.give(std::mem::take(&mut self.data));
        }
    }
}

impl<T: Number> Clone for Buffer<T> {
    fn clone(&self) -> Self {
        let mut copy = Self::new(self.len(), self.pool());
        copy.extend(self);
        copy
    }
}

impl<T: Number> PartialEq for Buffer<T> {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl<T: Number> Deref for Buffer<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.data
    }
}

impl<T: Number> DerefMut for Buffer<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_comes_back() {
        let pool = Arc::new(Pool::default());
        let zeros = |size: usize| Buffer::<u16>::zeros(size, Some(&pool));
        let count = || pool.change(|spare: &mut Spare<u16>| spare.pieces.len());
        let (large, small) = (zeros(4 * LEAST), zeros(2 * LEAST));
        let copy = small.clone();
        assert!(copy == small && copy != large);
        let places = [large.as_ptr(), small.as_ptr()];
        drop((large, small));
        assert_eq!(count(), 2);
        // The one that fits best is taken.
        let mut again = Buffer::<u16>::new(2 * LEAST - 5, Some(&pool));
        assert_eq!((again.len(), again.as_ptr()), (0, places[1]));
        again.extend(&[1, 2, 3]);
        again.repeat(2);
        assert_eq!(*again, [1, 2, 3, 2, 3]);
        drop(again);
        let again = zeros(2 * LEAST);
        assert_eq!(again.as_ptr(), places[1]);
        assert!(again.iter().all(|v| *v == 0));
        let other = zeros(3 * LEAST);
        assert_eq!((count(), other.as_ptr()), (0, places[0]));
        // What is small is not worth it.
        drop(zeros(LEAST - 1));
        assert_eq!(count(), 0);
        drop((again, other, copy));
        for _ in 0..PATIENCE {
            pool.next();
            assert_eq!(count(), 3);
        }
        pool.next();
        assert_eq!(count(), 0);
    }
}
