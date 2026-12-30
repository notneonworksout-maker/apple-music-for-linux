//! Bounded newline-delimited JSON IPC. A malformed/oversize peer is closed
//! instead of accumulating an arbitrary-length frame in RAM.
use std::io::{Error, ErrorKind, Result};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

pub(crate) const CLIENT_FRAME_LIMIT: usize = 256 * 1024;
pub(crate) const WORKER_FRAME_LIMIT: usize = 4 * 1024 * 1024;

pub(crate) async fn read_frame<R: AsyncBufRead + Unpin>(reader: &mut R, limit: usize) -> Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            if bytes.is_empty() { return Ok(None); }
            return Err(Error::new(ErrorKind::UnexpectedEof, "Unterminated IPC frame"));
        }
        let newline = chunk.iter().position(|b| *b == b'\n');
        let count = newline.unwrap_or(chunk.len());
        if count > limit.saturating_sub(bytes.len()) {
            return Err(Error::new(ErrorKind::InvalidData, "IPC frame exceeds size limit"));
        }
        bytes.extend_from_slice(&chunk[..count]);
        reader.consume(count + usize::from(newline.is_some()));
        if newline.is_some() {
            return String::from_utf8(bytes).map(Some)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "Malformed IPC UTF-8"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;
    #[tokio::test]
    async fn fragmented_exact_limit_then_another_frame() {
        let mut reader = BufReader::with_capacity(2,&b"abcd\nnext\n"[..]);
        assert_eq!(read_frame(&mut reader,4).await.unwrap().as_deref(),Some("abcd"));
        assert_eq!(read_frame(&mut reader,4).await.unwrap().as_deref(),Some("next"));
        assert!(read_frame(&mut reader,4).await.unwrap().is_none());
    }
    #[tokio::test]
    async fn rejects_oversize_before_delimiter_and_truncated_or_invalid_frames() {
        for data in [&b"12345"[..],&b"12345\n"[..],&b"abc"[..],&b"\xff\n"[..]] {
            let mut reader=BufReader::with_capacity(2,data);
            assert!(read_frame(&mut reader,4).await.is_err());
        }
    }
}
