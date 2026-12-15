use std::future::Future;
use std::pin::Pin;

use tokio::sync::mpsc::UnboundedSender;

type TaskFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A batch of asynchronous messages to run on the UI's Tokio runtime.
pub struct Task<T> {
    futures: Vec<TaskFuture<T>>,
}

impl<T: Send + 'static> Task<T> {
    pub fn none() -> Self {
        Self {
            futures: Vec::new(),
        }
    }

    pub fn done(message: T) -> Self {
        Self {
            futures: vec![Box::pin(std::future::ready(message))],
        }
    }

    pub fn perform<A, Fut, F>(future: Fut, map: F) -> Self
    where
        A: Send + 'static,
        Fut: Future<Output = A> + Send + 'static,
        F: FnOnce(A) -> T + Send + 'static,
    {
        Self {
            futures: vec![Box::pin(async move { map(future.await) })],
        }
    }

    pub fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
        Self {
            futures: tasks.into_iter().flat_map(|task| task.futures).collect(),
        }
    }

    pub(crate) fn spawn(self, output: UnboundedSender<T>) {
        for future in self.futures {
            let output = output.clone();
            tokio::spawn(async move {
                let _ = output.send(future.await);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Task;

    #[tokio::test]
    async fn batch_sends_each_task_result() {
        let (output, mut messages) = tokio::sync::mpsc::unbounded_channel();
        Task::batch([Task::done(2), Task::perform(async { 3 }, |value| value * 2)]).spawn(output);

        let mut received = [
            messages.recv().await.unwrap(),
            messages.recv().await.unwrap(),
        ];
        received.sort_unstable();
        assert_eq!(received, [2, 6]);
    }
}
