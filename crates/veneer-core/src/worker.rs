//! Runs a `Backend` on its own thread. A COM-backed backend must be created and used on one
//! thread, and the UI must never block on registry or shell calls, so callers send closures here
//! and await the answer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;

use futures_channel::oneshot;

use crate::backend::Backend;
use crate::store::Store;

type Job = Box<dyn FnOnce(&mut dyn Backend, &Store) + Send>;

/// Handle to the backend thread. Jobs run one at a time, in the order they were submitted. The
/// thread ends when the last handle is dropped.
pub struct BackendWorker {
    jobs: mpsc::Sender<Job>,
}

impl BackendWorker {
    /// Starts the thread; `make` runs on it, so the backend is born where it will live.
    pub fn spawn(
        make: impl FnOnce() -> Box<dyn Backend> + Send + 'static,
        store: Store,
    ) -> BackendWorker {
        let (jobs, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("veneer-backend".into())
            .spawn(move || {
                let mut backend = make();
                for job in rx {
                    // A panicking job must not kill the thread: later calls would hang up.
                    // Its caller sees the receiver cancelled.
                    let _ = catch_unwind(AssertUnwindSafe(|| job(&mut *backend, &store)));
                }
            })
            .expect("cannot start the backend thread");
        BackendWorker { jobs }
    }

    /// Queues `f` and returns a future of its result. Resolves to `Err(Canceled)` if `f`
    /// panicked or the thread is gone.
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut dyn Backend, &Store) -> R + Send + 'static,
    ) -> oneshot::Receiver<R> {
        let (tx, rx) = oneshot::channel();
        let job: Job = Box::new(move |backend, store| {
            let _ = tx.send(f(backend, store));
        });
        // If the thread is gone the job (and `tx`) drop here, which cancels `rx`.
        let _ = self.jobs.send(job);
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;
    use std::sync::{Arc, Mutex};

    #[test]
    fn jobs_run_in_order_on_one_thread() {
        let tmp = tempfile::tempdir().unwrap();
        let worker = BackendWorker::spawn(|| Box::new(MockBackend::new()), Store::new(tmp.path()));
        let log = Arc::new(Mutex::new(Vec::new()));
        let main_thread = thread::current().id();
        let receivers: Vec<_> = (0..20)
            .map(|i| {
                let log = log.clone();
                worker.call(move |b, _| {
                    log.lock().unwrap().push(i);
                    // State carries over between calls.
                    let on = b.marker();
                    b.set_marker(!on).unwrap();
                    thread::current().id()
                })
            })
            .collect();
        for rx in receivers {
            assert_ne!(futures_executor::block_on(rx).unwrap(), main_thread);
        }
        assert_eq!(*log.lock().unwrap(), (0..20).collect::<Vec<_>>());
        let marker = futures_executor::block_on(worker.call(|b, _| b.marker())).unwrap();
        assert!(!marker, "20 toggles end where they began");
    }

    #[test]
    fn a_panicking_job_does_not_stop_the_worker() {
        let tmp = tempfile::tempdir().unwrap();
        let worker = BackendWorker::spawn(|| Box::new(MockBackend::new()), Store::new(tmp.path()));
        let bad = worker.call(|_, _| -> u32 { panic!("boom") });
        assert!(futures_executor::block_on(bad).is_err());
        let ok = worker.call(|b, _| b.name());
        assert_eq!(futures_executor::block_on(ok).unwrap(), "Mock");
    }
}
