//! macOS transport: ImageCaptureCore. Placeholder until implemented.
use super::{Candidate, Session, TransportError};

pub fn list() -> Result<Vec<Candidate>, TransportError> {
    Err(TransportError::Unsupported)
}

pub fn open(_id: &str) -> Result<Box<dyn Session>, TransportError> {
    Err(TransportError::Unsupported)
}
