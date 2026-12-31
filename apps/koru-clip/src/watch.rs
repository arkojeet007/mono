// SPDX-License-Identifier: MPL-2.0

//! **The port after `commit`** (TECHNICAL §10, "Cancel is honoured until
//! step 10 is sent, and not after").
//!
//! Once `commit` is in, the helper builds and publishes the clip and reads
//! nothing more on its own thread. The port is still the browser's: it may
//! send `cancel`, or go away. A thread keeps reading it, and the publication
//! asks what it heard **immediately before the one send**:
//!
//! - **Nothing:** the publication is sent, and from then on the Store's answer
//!   is the answer (D16), whatever the browser says meanwhile.
//! - **`cancel` for this clip:** nothing is sent; `cancelled`.
//! - **The port went away:** nothing is sent, and there is no one to tell.
//! - **Anything else:** the contract allows only `cancel` after `commit`;
//!   nothing is sent, `protocol`.
//!
//! The first thing heard is the one that counts, and the thread stops there.
//! While it is blocked on a port that stays open, the helper answers and
//! exits; the thread goes with the process.

use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};

use clip::contract::{self, FromExtension};
use clip::frame;

/// What the port said after `commit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Nothing,
    Cancel,
    Lost,
    Protocol,
}

/// The thread reading the port after `commit`.
pub struct Watch {
    heard: Arc<Mutex<Heard>>,
}

impl Watch {
    /// Read `port` from here on, for `clip_id`.
    pub fn start(mut port: impl Read + Send + 'static, clip_id: uuid::Uuid) -> Self {
        let heard = Arc::new(Mutex::new(Heard::Nothing));
        let seen = Arc::clone(&heard);
        let spawned = std::thread::Builder::new()
            .name("koru-clip-port".into())
            .spawn(move || {
                // One message is all there may be: the first decides.
                let event = match frame::read(&mut port) {
                    Ok(Some(body)) => match contract::decode_from_extension(&body) {
                        Ok(FromExtension::Cancel(cancel)) if cancel.clip_id == clip_id => {
                            Heard::Cancel
                        }
                        _ => Heard::Protocol,
                    },
                    Err(frame::FrameError::TooLong(_)) => Heard::Protocol,
                    Ok(None) | Err(frame::FrameError::Io(_)) => Heard::Lost,
                };
                let mut heard = seen.lock().unwrap_or_else(PoisonError::into_inner);
                if *heard == Heard::Nothing {
                    *heard = event;
                }
            });
        if spawned.is_err() {
            // No thread, no watch: the publication goes ahead, and a cancel
            // is answered with what the Store did, as one after the send is.
            tracing::warn!("the port could not be watched after commit");
        }
        Self { heard }
    }

    /// What has been heard so far. Once it is not [`Heard::Nothing`], it
    /// never changes.
    pub fn heard(&self) -> Heard {
        *self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
