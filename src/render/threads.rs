//! Sharing work between threads, if there is enough of it.

use std::sync::{Mutex, PoisonError};
use std::thread;

/// Starting a thread is only worth it for this many nanoseconds of work.
const ENOUGH: usize = 200_000;

/// How many threads to use for work that takes about this many nanoseconds.
pub(super) fn useful(effort: usize, limit: usize) -> usize {
    (effort / ENOUGH).min(limit).max(1)
}

/// Does all jobs on as many threads as there are tools. The calling thread is
/// one of them.
pub(super) fn share<J: Send, T: Send>(
    jobs: impl Iterator<Item = J> + Send,
    tools: &mut [T],
    work: impl Fn(J, &mut T) + Sync,
) {
    let Some((first, others)) = tools.split_first_mut() else {
        return;
    };
    if others.is_empty() {
        jobs.for_each(|job| work(job, first));
        return;
    }
    let jobs = Mutex::new(jobs);
    let work = |tools: &mut T| {
        loop {
            let next = jobs.lock().unwrap_or_else(PoisonError::into_inner).next();
            match next {
                Some(job) => work(job, tools),
                None => break,
            }
        }
    };
    thread::scope(|scope| {
        for tools in others {
            // Where there are no threads, this one does everything.
            let builder = thread::Builder::new();
            if builder.spawn_scoped(scope, || work(tools)).is_err() {
                break;
            }
        }
        work(first);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_job_is_done_once() {
        assert_eq!(useful(1000, 8), 1);
        assert_eq!(useful(ENOUGH * 3, 8), 3);
        assert_eq!(useful(ENOUGH * 100, 8), 8);
        assert_eq!(useful(ENOUGH * 100, 0), 1);
        for threads in [1, 4] {
            let mut sums = vec![0; threads];
            share(1..=1000, &mut sums, |job, sum| *sum += job);
            assert_eq!(sums.iter().sum::<i32>(), 500_500);
        }
    }
}
