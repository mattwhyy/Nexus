//! Runs a blocking system call on its own thread and hands the result back as a future, so the
//! UI thread awaits it instead of waiting on it. A call that hangs keeps only its own thread.

use std::future::Future;
use std::thread;

use futures::channel::oneshot;

pub fn run<T, F>(name: &str, f: F) -> impl Future<Output = Option<T>> + use<T, F>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    let spawned = thread::Builder::new().name(name.into()).spawn(move || {
        let _ = tx.send(f());
    });
    if let Err(e) = &spawned {
        log::error!("could not start thread {name}: {e}");
    }
    async move { rx.await.ok() }
}
