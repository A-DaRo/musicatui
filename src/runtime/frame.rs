//! The wire format between a detachable UI's server and its clients: one byte of kind, four bytes
//! of length (big endian), the payload. Only `std` is used, so the test driver shares it.

use std::io::{self, Read};

pub(crate) const FRAME_DATA: u8 = 0;
const FRAME_RESIZE: u8 = 1;
const FRAME_DETACH: u8 = 2;
/// A frame bigger than this is a broken peer, not data.
pub(crate) const MAX_FRAME: usize = 1 << 20;

/// One message between client and server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
  /// Terminal bytes: keys from the client, screen output from the server.
  Data(Vec<u8>),
  /// The client's window size.
  Resize { cols: u16, rows: u16 },
  /// The server asks the client to leave.
  Detach,
}

impl Frame {
  pub(crate) fn encode(&self) -> Vec<u8> {
    let (kind, payload) = match self {
      Frame::Data(bytes) => (FRAME_DATA, bytes.clone()),
      Frame::Resize { cols, rows } => {
        let mut payload = cols.to_be_bytes().to_vec();
        payload.extend_from_slice(&rows.to_be_bytes());
        (FRAME_RESIZE, payload)
      }
      Frame::Detach => (FRAME_DETACH, Vec::new()),
    };
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    out
  }

  /// Reads one frame. `Ok(None)` at a clean end of the stream.
  pub(crate) fn read_from(reader: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut head = [0u8; 5];
    match reader.read_exact(&mut head) {
      Ok(()) => {}
      Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
      Err(error) => return Err(error),
    }
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_FRAME {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "frame too large",
      ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    match head[0] {
      FRAME_DATA => Ok(Some(Frame::Data(payload))),
      FRAME_RESIZE if len == 4 => Ok(Some(Frame::Resize {
        cols: u16::from_be_bytes([payload[0], payload[1]]),
        rows: u16::from_be_bytes([payload[2], payload[3]]),
      })),
      FRAME_DETACH => Ok(Some(Frame::Detach)),
      _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unknown frame")),
    }
  }
}
