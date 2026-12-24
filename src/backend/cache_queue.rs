//! The account caches' disk work, in the order it was asked for and off the
//! command loop, which would otherwise wait for every write to reach the disk.

use std::future::Future;
use std::pin::Pin;

use tokio::sync::{mpsc, oneshot};

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Reads, writes and removals of the account caches run one after another: a
/// read sees what was written before it, and a removal is not undone by a
/// write asked for earlier.
pub(super) struct CacheQueue {
    jobs: mpsc::UnboundedSender<Job>,
    worker: tokio::task::JoinHandle<()>,
}

impl CacheQueue {
    pub(super) fn spawn() -> Self {
        let (jobs, mut queued) = mpsc::unbounded_channel::<Job>();
        let worker = tokio::spawn(async move {
            while let Some(job) = queued.recv().await {
                job.await;
            }
        });
        Self { jobs, worker }
    }

    pub(super) fn push(&self, job: impl Future<Output = ()> + Send + 'static) {
        // The worker outlives the queue's sender, so this does not fail.
        let _ = self.jobs.send(Box::pin(job));
    }

    /// Waits until everything asked for so far is done.
    pub(super) async fn drain(&self) {
        let (done, finished) = oneshot::channel();
        self.push(async move {
            let _ = done.send(());
        });
        let _ = finished.await;
    }

    /// Finishes the queued work and stops.
    pub(super) async fn finish(self) {
        drop(self.jobs);
        let _ = self.worker.await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn jobs_run_in_order_without_holding_up_the_caller() {
        let done = Arc::new(Mutex::new(Vec::new()));
        let queue = CacheQueue::spawn();
        for (number, delay) in [(1, 30), (2, 0)] {
            let done = Arc::clone(&done);
            queue.push(async move {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                done.lock().unwrap().push(number);
            });
        }
        assert!(done.lock().unwrap().is_empty(), "the caller does not wait");
        queue.drain().await;
        assert_eq!(*done.lock().unwrap(), [1, 2]);
        queue.finish().await;
    }
}
