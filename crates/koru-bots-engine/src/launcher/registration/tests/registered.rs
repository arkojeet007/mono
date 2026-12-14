// SPDX-License-Identifier: MPL-2.0
//! Exercise the actual registration stream without a socket or a process.
use super::*;
use crate::{authority::Worker, carrier};
use std::io::{self, Cursor, Read, Write};

struct Wire {
    incoming: mpsc::Receiver<Vec<u8>>,
    outgoing: mpsc::Sender<Vec<u8>>,
    frame: Cursor<Vec<u8>>,
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.frame.position() as usize == self.frame.get_ref().len() {
            let Ok(next) = self.incoming.recv_timeout(TIMEOUT) else {
                return Ok(0);
            };
            self.frame = Cursor::new(next);
        }
        self.frame.read(buf)
    }
}

impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.outgoing
            .send(bytes.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct RegisteredWorker {
    gate: Arc<Gate>,
    wire: Wire,
    requests: mpsc::Receiver<carrier::Request>,
}

impl RegisteredWorker {
    pub(crate) fn new(worker: Worker) -> (Self, Event) {
        let mut gate = gate();
        gate.bootstrap.bot = worker.bot;
        gate.bootstrap.incarnation = worker.incarnation;
        let gate = Arc::new(gate);
        let registry = Arc::new(Mutex::new(BTreeMap::from([(worker.bot, gate.clone())])));
        let (events, event) = mpsc::channel();
        let (sender, requests) = mpsc::sync_channel(1);
        let (outgoing, server) = mpsc::channel();
        let (client, incoming) = mpsc::channel();
        let mut wire = Wire {
            outgoing,
            incoming,
            frame: Cursor::default(),
        };
        let peer = Wire {
            outgoing: client,
            incoming: server,
            frame: Cursor::default(),
        };
        let permit = Permit(Arc::new(AtomicU32::new(1)));
        std::thread::spawn(move || connection(peer, registry, events, sender, permit));
        koru_ipc::frame::write_frame(&mut wire, VERSION, &request(&gate)).unwrap();
        assert!(matches!(
            koru_ipc::frame::read_frame(&mut wire),
            Ok((VERSION, Reply::Registered))
        ));
        let registered = event.recv_timeout(TIMEOUT).unwrap();
        (
            Self {
                gate,
                wire,
                requests,
            },
            registered,
        )
    }

    pub(crate) fn call(
        &mut self,
        command: carrier::Command,
        handle: impl FnOnce(Worker, carrier::Command) -> carrier::Reply,
    ) -> carrier::Reply {
        assert!(!self.gate.stopping.load(Ordering::Acquire));
        koru_ipc::frame::write_frame(&mut self.wire, VERSION, &command).unwrap();
        let request = self.requests.recv_timeout(TIMEOUT).unwrap();
        request
            .reply
            .send(handle(request.worker, request.command))
            .unwrap();
        let (VERSION, Reply::Control(response)) =
            koru_ipc::frame::read_frame(&mut self.wire).unwrap()
        else {
            panic!("registration stopped before final report")
        };
        response
    }

    pub(crate) fn stop(&self) {
        self.gate.stopping.store(true, Ordering::Release);
    }
}
