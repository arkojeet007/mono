// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_api_client::directory_roots::{
    DirectorySearchQuery, READ_SCOPE, RefreshDirectories, SEARCH_CAPABILITY, WRITE_SCOPE,
};
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Read {
    pub sequence: u64,
    pub workspace: WorkspaceId,
    pub query: String,
    pub offset: u32,
    pub refresh: bool,
}

pub(super) struct Failure {
    pub message: String,
    pub unsupported: bool,
}
pub(super) struct Answer {
    pub request: Read,
    pub result: Result<DirectorySearchPage, Failure>,
}
pub(super) struct Reader {
    send: Sender<Read>,
    receive: Receiver<Answer>,
}

pub(super) fn cooldown_blocks(
    retry_after: Option<Instant>,
    now: Instant,
    refresh: &[WorkspaceId],
) -> bool {
    refresh.is_empty() && retry_after.is_some_and(|deadline| now < deadline)
}

impl Reader {
    pub fn start(root: Option<std::path::PathBuf>) -> std::io::Result<Self> {
        let (send, receive) = mpsc::channel::<Read>();
        let (answers, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("directory-search-ui".into())
            .spawn(move || {
                let mut client: Option<koru_api_client::Client> = None;
                let mut retry_after: Option<Instant> = None;
                while let Ok(mut request) = receive.recv() {
                    // Preserve explicit refresh requests even when newer typing
                    // supersedes the page they were initially attached to.
                    let mut refresh = Vec::new();
                    if request.refresh {
                        refresh.push(request.workspace);
                    }
                    while let Ok(newer) = receive.try_recv() {
                        if newer.refresh && !refresh.contains(&newer.workspace) {
                            refresh.push(newer.workspace);
                        }
                        request = newer;
                    }
                    let result = (|| {
                        if cooldown_blocks(retry_after, Instant::now(), &refresh) {
                            return Err(Failure {
                                message: "The local search service is not answering".into(),
                                unsupported: false,
                            });
                        }
                        if client.is_none() {
                            client = Some(
                                match &root {
                                    Some(root) => koru_api_client::Client::connect_at_first_party(
                                        koru_channel::segment(),
                                        root,
                                        &[READ_SCOPE, WRITE_SCOPE],
                                    ),
                                    None => koru_api_client::Client::connect_first_party(
                                        koru_channel::segment(),
                                        &[READ_SCOPE, WRITE_SCOPE],
                                    ),
                                }
                                .map_err(|error| Failure {
                                    message: error.to_string(),
                                    unsupported: false,
                                })?,
                            );
                        }
                        let connected = client.as_ref().expect("connected above");
                        if !connected
                            .capabilities()
                            .iter()
                            .any(|capability| capability == SEARCH_CAPABILITY)
                        {
                            return Err(Failure {
                                message: "Directory search is unavailable on this gateway".into(),
                                unsupported: true,
                            });
                        }
                        for workspace in refresh {
                            connected
                                .directory_roots()
                                .refresh(&RefreshDirectories { workspace })
                                .map_err(|error| Failure {
                                    message: error.to_string(),
                                    unsupported: false,
                                })?;
                        }
                        connected
                            .directory_roots()
                            .search(&DirectorySearchQuery {
                                workspace: request.workspace,
                                query: request.query.clone(),
                                offset: request.offset,
                                limit: 50,
                            })
                            .map_err(|error| Failure {
                                message: error.to_string(),
                                unsupported: false,
                            })
                    })();
                    if result.as_ref().is_err_and(|error| !error.unsupported) {
                        client = None;
                        retry_after = Some(Instant::now() + Duration::from_secs(1));
                    } else {
                        retry_after = None;
                    }
                    if answers.send(Answer { request, result }).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send,
            receive: replies,
        })
    }
    pub fn request(&self, request: Read) -> bool {
        self.send.send(request).is_ok()
    }
    pub fn drain(&self) -> (Vec<Answer>, bool) {
        let mut answers = Vec::new();
        loop {
            match self.receive.try_recv() {
                Ok(answer) => answers.push(answer),
                Err(mpsc::TryRecvError::Empty) => return (answers, false),
                Err(mpsc::TryRecvError::Disconnected) => return (answers, true),
            }
        }
    }
    #[cfg(test)]
    pub fn test_pair() -> (Self, Receiver<Read>, Sender<Answer>) {
        let (send, requests) = mpsc::channel();
        let (answers, receive) = mpsc::channel();
        (Self { send, receive }, requests, answers)
    }
}
