//! Length-prefixed JSON frames with hard size limits.

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::protocol::limits;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("the other side sent a message of {0} bytes, which is over the limit")]
    TooLarge(u64),
    #[error("the other side sent a message this version does not understand: {0}")]
    Malformed(#[from] serde_json::Error),
    #[error("connection interrupted: {0}")]
    Io(#[from] std::io::Error),
}

pub async fn write<W, T>(writer: &mut W, message: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let json = serde_json::to_vec(message)?;
    if json.len() > limits::FRAME {
        return Err(FrameError::TooLarge(json.len() as u64));
    }
    let mut packet = Vec::with_capacity(json.len() + 4);
    packet.extend_from_slice(&(json.len() as u32).to_be_bytes());
    packet.extend_from_slice(&json);
    writer.write_all(&packet).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    read_at_most(reader, limits::FRAME).await
}

/// Like [`read`] with a smaller limit, for peers that are not trusted yet.
pub async fn read_at_most<R, T>(reader: &mut R, max: usize) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let len = reader.read_u32().await? as usize;
    if len > max {
        return Err(FrameError::TooLarge(len as u64));
    }
    let mut json = Vec::new();
    // `take` plus `read_to_end` grows with the data that really arrives, so a
    // false length cannot make us reserve memory up front.
    reader.take(len as u64).read_to_end(&mut json).await?;
    if json.len() != len {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(serde_json::from_slice(&json)?)
}

/// Reads exactly `len` bytes, refusing anything over `max`.
pub async fn read_body<R>(reader: &mut R, len: u64, max: u64) -> Result<Vec<u8>, FrameError>
where
    R: AsyncRead + Unpin,
{
    if len > max {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = Vec::new();
    reader.take(len).read_to_end(&mut body).await?;
    if body.len() as u64 != len {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let mut wire = Vec::new();
        write(&mut wire, &vec!["a", "b"]).await.unwrap();
        let back: Vec<String> = read(&mut wire.as_slice()).await.unwrap();
        assert_eq!(back, ["a", "b"]);
    }

    #[tokio::test]
    async fn oversized_and_truncated_frames_fail() {
        let huge = u32::MAX.to_be_bytes();
        let result: Result<String, _> = read(&mut huge.as_slice()).await;
        assert!(matches!(result, Err(FrameError::TooLarge(_))));

        let mut short = 10u32.to_be_bytes().to_vec();
        short.extend_from_slice(b"\"a\"");
        let result: Result<String, _> = read(&mut short.as_slice()).await;
        assert!(matches!(result, Err(FrameError::Io(_))));

        assert!(matches!(
            read_body(&mut [0u8; 4].as_slice(), 10, 5).await,
            Err(FrameError::TooLarge(10))
        ));
    }
}
