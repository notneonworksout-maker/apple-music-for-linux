use std::io;
use std::process::ExitStatus;
use std::time::Duration;
use tokio::process::Child;

/// Wait for the already-requested graceful exit, then terminate and reap
/// only this owned child if it exceeds the bounded grace period.
pub(crate) async fn reap_owned_child(child: &mut Child, grace: Duration) -> io::Result<ExitStatus> {
    match tokio::time::timeout(grace, child.wait()).await {
        Ok(result) => result,
        Err(_) => {
            // kill() waits on the child. wait() remains safe if it already
            // exited between timeout and kill.
            if let Err(error) = child.kill().await {
                if let Some(status) = child.try_wait()? { return Ok(status); }
                return Err(error);
            }
            child.wait().await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::process::Command;
    #[tokio::test]
    async fn reaps_graceful_exit_and_terminates_unresponsive_owned_child() {
        let mut quick = Command::new("/bin/true").kill_on_drop(true).spawn().unwrap();
        assert!(reap_owned_child(&mut quick, Duration::from_secs(1)).await.unwrap().success());
        assert!(quick.id().is_none());
        let mut hung = Command::new("/bin/sleep").arg("30").kill_on_drop(true).spawn().unwrap();
        let status = tokio::time::timeout(Duration::from_secs(2),
            reap_owned_child(&mut hung, Duration::from_millis(30))).await.unwrap().unwrap();
        assert!(!status.success());
        assert!(hung.id().is_none());
    }
}
