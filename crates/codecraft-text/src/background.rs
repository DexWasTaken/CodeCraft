//! Short work on other threads. The threads are used again: with some graphics drivers every new one costs
//! memory that never comes back.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError, mpsc};

type Work = Box<dyn FnOnce() + Send>;

/// The threads that have nothing to do.
static IDLE: Mutex<Vec<mpsc::Sender<Work>>> = Mutex::new(Vec::new());

/// Run `work` on a thread that has nothing to do, or else on a new one. It never waits for other work.
pub fn run(work: impl FnOnce() + Send + 'static) {
    let idle = IDLE.lock().unwrap_or_else(PoisonError::into_inner).pop();
    let work: Work = Box::new(work);
    let left = match idle {
        Some(thread) => thread.send(work).err().map(|e| e.0),
        None => Some(work),
    };
    if let Some(work) = left {
        std::thread::spawn(move || stay(work));
    }
}

fn stay(mut work: Work) {
    let (tx, rx) = mpsc::channel();
    loop {
        // A panic only ends the work, as it would with a thread of its own.
        let _ = catch_unwind(AssertUnwindSafe(work));
        IDLE.lock().unwrap_or_else(PoisonError::into_inner).push(tx.clone());
        match rx.recv() {
            Ok(next) => work = next,
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_used_again_survive_a_panic_and_never_wait() {
        let on = |fails: bool| {
            let (tx, rx) = mpsc::channel();
            run(move || {
                tx.send(std::thread::current().id()).unwrap();
                assert!(!fails, "on purpose");
            });
            let id = rx.recv().unwrap();
            while IDLE.lock().unwrap().is_empty() {
                std::thread::yield_now();
            }
            id
        };
        let first = on(true);
        assert_eq!((on(false), on(false)), (first, first));
        // The second one gets a thread of its own, as the first is still busy.
        let (tx, rx) = mpsc::channel::<()>();
        let (done, all) = mpsc::channel();
        run(move || {
            let _ = rx.recv();
        });
        run(move || done.send(1).unwrap());
        assert_eq!(all.recv(), Ok(1));
        drop(tx);
    }
}
