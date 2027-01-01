//! A connection once both ends have proved who they are. The frames of
//! [`crate::wire`] travel in encrypted records:
//!
//! ```text
//! u32 LE length | ChaCha20-Poly1305 of up to 64 KiB, and its tag
//! ```
//!
//! A record's nonce is its place in the stream and each direction has a key
//! of its own, so one altered, dropped, repeated or reordered ends the
//! connection.

use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{Shutdown, TcpStream};

use asterune_platform::time::Duration;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce, Tag};

use crate::crypto::Keys;

const RECORD: usize = 64 << 10;
const LENGTH: usize = 4;
const TAG: usize = 16;

fn nonce(record: u64) -> Nonce {
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&record.to_le_bytes());
    Nonce::from(nonce)
}

pub fn studio(stream: TcpStream, keys: &Keys) -> Result<(Reader, Writer)> {
    ends(stream, &keys.from_device, &keys.from_studio)
}

pub fn device(stream: TcpStream, keys: &Keys) -> Result<(Reader, Writer)> {
    ends(stream, &keys.from_studio, &keys.from_device)
}

fn ends(stream: TcpStream, receive: &[u8; 32], send: &[u8; 32]) -> Result<(Reader, Writer)> {
    Ok((
        Reader(Opener::new(stream.try_clone()?, receive)),
        Writer(Sealer::new(stream, send)),
    ))
}

pub struct Reader(Opener<TcpStream>);

impl Reader {
    pub fn set_read_timeout(&self, patience: Option<Duration>) -> Result<()> {
        self.0.stream.set_read_timeout(patience)
    }
}

impl Read for Reader {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        self.0.read(into)
    }
}

pub struct Writer(Sealer<TcpStream>);

impl Writer {
    pub fn socket(&self) -> Result<TcpStream> {
        self.0.stream.try_clone()
    }

    pub fn close(&self) {
        let _ = self.0.stream.shutdown(Shutdown::Both);
    }
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> Result<()> {
        self.0.flush()
    }
}

struct Sealer<S> {
    stream: S,
    cipher: ChaCha20Poly1305,
    sent: u64,
    record: Vec<u8>,
}

impl<S: Write> Sealer<S> {
    fn new(stream: S, key: &[u8; 32]) -> Self {
        Self {
            stream,
            cipher: ChaCha20Poly1305::new(&Key::from(*key)),
            sent: 0,
            record: vec![0; LENGTH],
        }
    }

    fn seal(&mut self) -> Result<()> {
        let tag = self
            .cipher
            .encrypt_inout_detached(&nonce(self.sent), &[], (&mut self.record[LENGTH..]).into())
            .map_err(|_| Error::other("a record could not be sealed"))?;
        self.sent += 1;
        self.record.extend_from_slice(&tag);
        let length = (self.record.len() - LENGTH) as u32;
        self.record[..LENGTH].copy_from_slice(&length.to_le_bytes());
        let sent = self.stream.write_all(&self.record);
        self.record.truncate(LENGTH);
        sent
    }
}

impl<S: Write> Write for Sealer<S> {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        let taken = bytes.len().min(RECORD - (self.record.len() - LENGTH));
        self.record.extend_from_slice(&bytes[..taken]);
        if self.record.len() - LENGTH == RECORD {
            self.seal()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> Result<()> {
        if self.record.len() > LENGTH {
            self.seal()?;
        }
        self.stream.flush()
    }
}

struct Opener<S> {
    stream: S,
    cipher: ChaCha20Poly1305,
    received: u64,
    record: Vec<u8>,
    at: usize,
}

impl<S: Read> Opener<S> {
    fn new(stream: S, key: &[u8; 32]) -> Self {
        Self {
            stream,
            cipher: ChaCha20Poly1305::new(&Key::from(*key)),
            received: 0,
            record: Vec::new(),
            at: 0,
        }
    }

    fn open(&mut self) -> Result<bool> {
        self.record.clear();
        self.at = 0;
        let mut length = [0; LENGTH];
        loop {
            match self.stream.read(&mut length[..1]) {
                Ok(0) => return Ok(false),
                Ok(_) => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        self.stream.read_exact(&mut length[1..])?;
        let length = u32::from_le_bytes(length) as usize;
        if !(TAG + 1..=RECORD + TAG).contains(&length) {
            return Err(altered());
        }
        self.record.resize(length, 0);
        let opened = self.stream.read_exact(&mut self.record).and_then(|()| {
            let (text, tag) = self.record.split_at_mut(length - TAG);
            let tag = Tag::try_from(&*tag).map_err(|_| altered())?;
            self.cipher
                .decrypt_inout_detached(&nonce(self.received), &[], text.into(), &tag)
                .map_err(|_| altered())
        });
        if let Err(error) = opened {
            self.record.clear();
            return Err(error);
        }
        self.record.truncate(length - TAG);
        self.received += 1;
        Ok(true)
    }
}

fn altered() -> Error {
    Error::new(
        ErrorKind::InvalidData,
        "the connection's data was altered on the way",
    )
}

impl<S: Read> Read for Opener<S> {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        if into.is_empty() || (self.at == self.record.len() && !self.open()?) {
            return Ok(0);
        }
        let taken = into.len().min(self.record.len() - self.at);
        into[..taken].copy_from_slice(&self.record[self.at..self.at + taken]);
        self.at += taken;
        Ok(taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    fn records(pieces: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut sealer = Sealer::new(Vec::new(), &KEY);
        pieces
            .iter()
            .map(|piece| {
                sealer.write_all(piece).unwrap();
                sealer.flush().unwrap();
                std::mem::take(&mut sealer.stream)
            })
            .collect()
    }

    fn opened(records: &[Vec<u8>], key: &[u8; 32]) -> (Vec<u8>, Result<()>) {
        let mut read = Vec::new();
        let result = Opener::new(records.concat().as_slice(), key).read_to_end(&mut read);
        (read, result.map(drop))
    }

    #[test]
    fn stream_larger_than_record_round_trips() {
        let sent: Vec<u8> = (0..RECORD * 2 + 17).map(|at| (at % 251) as u8).collect();
        let wire = records(&[&sent]);
        assert_eq!(wire[0].len(), sent.len() + 3 * (LENGTH + TAG));
        let (read, result) = opened(&wire, &KEY);
        result.unwrap();
        assert!(read == sent, "read back what was sent");
    }

    #[test]
    fn record_validation_rejects_sequence_and_payload_errors() {
        let wire = records(&[b"one", b"two", b"three"]);
        let mut altered = wire.clone();
        *altered[1].last_mut().unwrap() ^= 1;
        let mut empty = wire.clone();
        empty[1] = vec![TAG as u8; 1];
        empty[1].extend([0; 3 + TAG]);
        let changed = |order: &[usize]| -> Vec<Vec<u8>> {
            order.iter().map(|&record| wire[record].clone()).collect()
        };
        for (what, stream) in [
            ("repeated", changed(&[0, 0])),
            ("reordered", changed(&[0, 2, 1])),
            ("dropped", changed(&[0, 2])),
            ("altered", altered),
            ("empty", empty),
        ] {
            let (read, result) = opened(&stream, &KEY);
            assert_eq!(read, b"one", "{what}");
            assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidData, "{what}");
        }
        assert!(opened(&wire, &[8; 32]).1.is_err(), "another key");
    }

    #[test]
    fn close_inside_record_is_error() {
        let whole = records(&[b"one"]);
        opened(&whole, &KEY).1.unwrap();
        for cut in [2, LENGTH, whole[0].len() - 1] {
            let (_, result) = opened(&[whole[0][..cut].to_vec()], &KEY);
            assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
        }
    }
}
