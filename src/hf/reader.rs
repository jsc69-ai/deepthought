//! Abbrechbares Lesen einer Antwort, auch wenn die Verbindung hängt.

use super::*;

/// Gelesene, noch nicht geschriebene Blöcke; bremst das Lesen bei langsamer Platte.
const BUFFERED_CHUNKS: usize = 16;

pub(super) enum BodyChunk {
    Data(Vec<u8>),
    End,
    Cancelled,
}

/// Liest den Body in einem eigenen Thread, damit ein blockierter Lesevorgang den
/// Abbruch nicht aufhält. Der Thread fasst keine Dateien an; nach einem Abbruch
/// endet er spätestens mit dem Zeitlimit der Verbindung.
pub(super) struct BodyReader {
    chunks: mpsc::Receiver<std::io::Result<Vec<u8>>>,
}

impl BodyReader {
    pub(super) fn spawn(mut body: Box<dyn Read + Send>) -> std::io::Result<Self> {
        let (sender, chunks) = mpsc::sync_channel(BUFFERED_CHUNKS);
        std::thread::Builder::new()
            .name("deepthought-hf-body".to_owned())
            .spawn(move || {
                loop {
                    let mut buffer = vec![0u8; DOWNLOAD_CHUNK];
                    let message = match body.read(&mut buffer) {
                        Ok(read) => {
                            buffer.truncate(read);
                            Ok(buffer)
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) => Err(error),
                    };
                    // Ein leerer Block meldet das Ende.
                    let last = message.as_ref().map_or(true, Vec::is_empty);
                    if sender.send(message).is_err() || last {
                        break;
                    }
                }
            })?;
        Ok(Self { chunks })
    }

    pub(super) fn next(&self, cancel: &AtomicBool) -> std::io::Result<BodyChunk> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(BodyChunk::Cancelled);
            }
            match self.chunks.recv_timeout(CANCEL_POLL_INTERVAL) {
                Ok(Ok(data)) if data.is_empty() => return Ok(BodyChunk::End),
                Ok(Ok(data)) => return Ok(BodyChunk::Data(data)),
                Ok(Err(error)) => return Err(error),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(std::io::Error::other("Lesevorgang unerwartet beendet"));
                }
            }
        }
    }
}
