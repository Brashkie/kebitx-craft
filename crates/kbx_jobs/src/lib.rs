//! Kebitx job system: a persistent thread pool with a blocking `parallel for`.
//!
//! Threads are created once at startup and reused every frame (no per-frame
//! thread spawning). The calling thread participates in the work.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

type Task = dyn Fn(usize) + Sync;

#[derive(Clone, Copy)]
struct TaskPtr(*const Task);
// SAFETY: the pointee is `Sync`, and `JobPool::run` keeps it alive until every
// worker has finished with it.
unsafe impl Send for TaskPtr {}

struct State {
    task: Option<TaskPtr>,
    next: usize,
    count: usize,
    pending: usize,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    work: Condvar,
    done: Condvar,
}

pub struct JobPool {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    submit: Mutex<()>,
}

impl JobPool {
    /// Creates a pool with `workers` background threads (0 = run everything inline).
    pub fn new(workers: usize) -> JobPool {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                task: None,
                next: 0,
                count: 0,
                pending: 0,
                shutdown: false,
            }),
            work: Condvar::new(),
            done: Condvar::new(),
        });
        let workers = (0..workers)
            .map(|i| {
                let s = Arc::clone(&shared);
                thread::Builder::new()
                    .name(format!("kbx-worker-{i}"))
                    .spawn(move || worker_loop(&s))
                    .expect("failed to spawn worker thread")
            })
            .collect();
        JobPool {
            shared,
            workers,
            submit: Mutex::new(()),
        }
    }

    /// Pool sized to the machine: one worker per logical CPU, minus the caller.
    pub fn with_available_parallelism() -> JobPool {
        let n = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        JobPool::new(n.saturating_sub(1))
    }

    /// Total threads that execute jobs (workers + calling thread).
    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// Runs `f(0..count)` across all threads and returns when every call finished.
    pub fn run<F: Fn(usize) + Sync>(&self, count: usize, f: F) {
        if count == 0 {
            return;
        }
        if self.workers.is_empty() || count == 1 {
            (0..count).for_each(&f);
            return;
        }
        let _guard = self.submit.lock().unwrap();
        let task: &(dyn Fn(usize) + Sync + '_) = &f;
        // SAFETY: we erase the lifetime only for the duration of this call; we
        // block below until `pending == 0`, so no worker touches `f` afterwards.
        let task: *const Task =
            unsafe { std::mem::transmute::<&(dyn Fn(usize) + Sync + '_), &'static Task>(task) };
        {
            let mut s = self.shared.state.lock().unwrap();
            s.task = Some(TaskPtr(task));
            s.next = 0;
            s.count = count;
            s.pending = count;
        }
        // No more threads than there is work for: waking one is not free.
        if count <= self.workers.len() {
            (1..count).for_each(|_| self.shared.work.notify_one());
        } else {
            self.shared.work.notify_all();
        }

        // The caller helps until the queue is drained.
        loop {
            let i = {
                let mut s = self.shared.state.lock().unwrap();
                if s.next >= s.count {
                    break;
                }
                s.next += 1;
                s.next - 1
            };
            f(i);
            let mut s = self.shared.state.lock().unwrap();
            s.pending -= 1;
        }

        let mut s = self.shared.state.lock().unwrap();
        while s.pending > 0 {
            s = self.shared.done.wait(s).unwrap();
        }
        s.task = None;
    }

    /// Parallel map: returns `[f(0), f(1), ..., f(count-1)]`.
    pub fn map<T: Send, F: Fn(usize) -> T + Sync>(&self, count: usize, f: F) -> Vec<T> {
        let slots: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
        self.run(count, |i| {
            *slots[i].lock().unwrap() = Some(f(i));
        });
        slots
            .into_iter()
            .map(|m| m.into_inner().unwrap().unwrap())
            .collect()
    }
}

fn worker_loop(shared: &Shared) {
    loop {
        let (task, index) = {
            let mut s = shared.state.lock().unwrap();
            loop {
                if s.shutdown {
                    return;
                }
                if let Some(t) = s.task {
                    if s.next < s.count {
                        s.next += 1;
                        break (t, s.next - 1);
                    }
                }
                s = shared.work.wait(s).unwrap();
            }
        };
        // SAFETY: see `JobPool::run`.
        unsafe { (*task.0)(index) };
        let mut s = shared.state.lock().unwrap();
        s.pending -= 1;
        if s.pending == 0 {
            shared.done.notify_all();
        }
    }
}

impl Drop for JobPool {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().shutdown = true;
        self.shared.work.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

/// Raw pointer that may be shared across job threads. The user guarantees that
/// concurrent jobs only touch disjoint regions behind it.
pub struct SyncPtr<T>(pub *mut T);

// By hand: a pointer can be copied whatever it points to.
impl<T> Clone for SyncPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for SyncPtr<T> {}
unsafe impl<T> Send for SyncPtr<T> {}
unsafe impl<T> Sync for SyncPtr<T> {}

impl<T> SyncPtr<T> {
    /// Use this inside closures: it makes the closure capture the whole
    /// `SyncPtr` (which is `Sync`) instead of the raw pointer field.
    #[inline]
    pub fn get(self) -> *mut T {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn runs_every_index_once() {
        let pool = JobPool::new(4);
        for _ in 0..100 {
            let sum = AtomicUsize::new(0);
            pool.run(1000, |i| {
                sum.fetch_add(i, Ordering::Relaxed);
            });
            assert_eq!(sum.load(Ordering::Relaxed), 999 * 1000 / 2);
        }
    }

    #[test]
    fn map_preserves_order() {
        let pool = JobPool::new(3);
        let v = pool.map(64, |i| i * 2);
        assert_eq!(v, (0..64).map(|i| i * 2).collect::<Vec<_>>());
    }
}
