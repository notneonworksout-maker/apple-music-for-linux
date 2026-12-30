use am_core::ipc::{RpcRequest, RpcResponse};
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use tokio::sync::{mpsc, oneshot, watch};

type Pending = HashMap<u64, oneshot::Sender<RpcResponse>>;
const MAX_PENDING: usize = 256;
pub(crate) const MAX_OUTGOING: usize = 32;

pub(crate) struct WorkerConnection {
    tx: mpsc::Sender<String>,
    pending: Mutex<Pending>,
    next_id: AtomicU64,
    closed: watch::Sender<bool>,
}

// Covers timeout, send failure and caller cancellation. Never hold the
// synchronous mutex across an await.
struct PendingGuard<'a> {
    connection: &'a WorkerConnection,
    id: u64,
}
impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.connection.lock_pending().remove(&self.id);
    }
}

impl WorkerConnection {
    pub(crate) fn new(tx: mpsc::Sender<String>) -> Self {
        Self {
            tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            closed: watch::channel(false).0,
        }
    }

    fn lock_pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn subscribe_closed(&self) -> watch::Receiver<bool> {
        self.closed.subscribe()
    }

    pub(crate) fn close(&self) {
        let mut pending = self.lock_pending();
        self.closed.send_replace(true);
        pending.clear();
    }

    pub(crate) fn complete(&self, id: u64, resp: RpcResponse) {
        if let Some(waiter) = self.lock_pending().remove(&id) {
            let _ = waiter.send(resp);
        }
    }

    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let line = serde_json::to_string(&RpcRequest::request(id, method, params))?;
        let (resp_tx, resp_rx) = oneshot::channel();

        {
            let mut pending = self.lock_pending();
            if *self.closed.borrow() || self.tx.is_closed() {
                return Err(anyhow!("Headless audio worker disconnected"));
            }
            if pending.len() >= MAX_PENDING || pending.contains_key(&id) {
                return Err(anyhow!("Worker request capacity exceeded"));
            }
            pending.insert(id, resp_tx);
            // Serialize channel publication with close so a retired worker
            // cannot receive a newly accepted request after its close.
            if let Err(error) = self.tx.try_send(line) {
                pending.remove(&id);
                return match error {
                    mpsc::error::TrySendError::Full(_) => Err(anyhow!("Worker outgoing queue full")),
                    mpsc::error::TrySendError::Closed(_) => Err(anyhow!("Headless audio worker disconnected")),
                };
            }
        }
        let _guard = PendingGuard { connection: self, id };

        match tokio::time::timeout(std::time::Duration::from_secs(20), resp_rx).await {
            Ok(Ok(resp)) => {
                if let Some(err) = resp.error {
                    Err(anyhow!("Worker RPC error ({}): {}", err.code, err.message))
                } else {
                    Ok(resp.result.unwrap_or(Value::Null))
                }
            }
            Ok(Err(_)) => Err(anyhow!("Worker closed before responding")),
            Err(_) => Err(anyhow!("Worker RPC timeout for method '{method}'")),
        }
    }

    pub(crate) fn notify(&self, method: &str, params: Value) {
        let mut pending = self.lock_pending();
        if *self.closed.borrow() { return; }
        if let Ok(line) = serde_json::to_string(&RpcRequest::notification(method, params)) {
            // A full queue means the worker can't keep up. Retire it rather
            // than silently losing a configuration or shutdown notification.
            if self.tx.try_send(line).is_err() {
                self.closed.send_replace(true);
                pending.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn disconnect_fails_pending_immediately_and_rejects_new_calls() {
        let (tx, mut rx) = mpsc::channel(MAX_OUTGOING);
        let conn = Arc::new(WorkerConnection::new(tx));
        let worker = conn.clone();
        let task = tokio::spawn(async move { worker.call("synthetic", json!({})).await });
        assert!(rx.recv().await.is_some());
        assert_eq!(conn.lock_pending().len(), 1);
        conn.close();
        let result = tokio::time::timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
        assert!(result.is_err());
        assert!(conn.lock_pending().is_empty());
        assert!(conn.call("synthetic", json!({})).await.is_err());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn cancellation_removes_pending_and_response_id_replay_is_harmless() {
        let (tx, mut rx) = mpsc::channel(MAX_OUTGOING);
        let conn = Arc::new(WorkerConnection::new(tx));
        let worker = conn.clone();
        let task = tokio::spawn(async move { worker.call("synthetic", json!({})).await });
        let line = rx.recv().await.unwrap();
        let req: RpcRequest = serde_json::from_str(&line).unwrap();
        let id = req.id.unwrap().as_u64().unwrap();
        task.abort();
        assert!(task.await.is_err());
        assert!(conn.lock_pending().is_empty());
        conn.complete(id, RpcResponse::ok(json!(id), json!("stale")));
        let worker = conn.clone();
        let next = tokio::spawn(async move { worker.call("synthetic", json!({})).await });
        let new: RpcRequest = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        let new_id = new.id.unwrap().as_u64().unwrap();
        assert_ne!(id, new_id);
        conn.complete(new_id, RpcResponse::ok(json!(new_id), json!("fresh")));
        assert_eq!(next.await.unwrap().unwrap(), json!("fresh"));
    }

    #[tokio::test]
    async fn pending_is_bounded_and_close_notifies_reader() {
        let (tx, _rx) = mpsc::channel(MAX_OUTGOING);
        let conn = WorkerConnection::new(tx);
        let mut closed = conn.subscribe_closed();
        for id in 1000..1000 + MAX_PENDING as u64 {
            let (tx, _rx) = oneshot::channel();
            conn.lock_pending().insert(id, tx);
        }
        assert!(conn.call("synthetic", json!({})).await.unwrap_err().to_string().contains("capacity"));
        conn.close();
        closed.changed().await.unwrap();
        assert!(*closed.borrow());
        assert!(conn.lock_pending().is_empty());
    }
    #[tokio::test]
    async fn bounded_outgoing_queue_is_fail_fast_and_notification_retires_stalled_worker() {
        let (tx,mut rx)=mpsc::channel(MAX_OUTGOING);
        let conn=WorkerConnection::new(tx);
        for _ in 0..MAX_OUTGOING {
            conn.notify("fixture",json!({}));
        }
        let error=conn.call("fixture",json!({})).await.unwrap_err().to_string();
        assert!(error.contains("queue full"));
        assert!(conn.lock_pending().is_empty());
        conn.notify("fixture",json!({}));
        assert!(*conn.subscribe_closed().borrow());
        assert!(conn.call("fixture",json!({})).await.is_err());
        let mut messages=0;
        while rx.try_recv().is_ok() { messages+=1; }
        assert_eq!(messages,MAX_OUTGOING);
    }

}
