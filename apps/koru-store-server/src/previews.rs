// SPDX-License-Identifier: MPL-2.0

//! The daemon's implementation of the Library's previews service (Library
//! PLAN.final §5.4): what a card draws and what a grid sorts by, read from
//! `projection.db` on its own read-only connection — the tasks port's lock
//! discipline, and nothing under the Store lock.
//!
//! **No sweep is asked for here.** A preview is a picture of what the read
//! model already holds; a document it has not reached is absent and its card
//! keeps its title. The Library asks again when the listing moves, which is
//! when the projector will have caught up.
//!
//! Content-free counters are published to the debug surface after every
//! answer — requests, documents asked and answered, milliseconds — never a
//! title, a text or an id (LOGGING.md).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use koru_projection::Projections;
use koru_store_api::routes::previews::PreviewService;
use koru_store_api::state::AppState;
use koru_store_wire::previews as wire;

pub struct PreviewPort {
    projections: Mutex<Projections>,
    /// `Weak` for the tasks port's reason: this port lives in `AppState`.
    state: Weak<AppState>,
    requests: AtomicU64,
    documents_asked: AtomicU64,
    documents_answered: AtomicU64,
    time_requests: AtomicU64,
    total_millis: AtomicU64,
}

/// The port, over its own connection to the read model, or `None` when the
/// read model will not open — the route then answers `projected: false`.
pub fn preview_port(
    derived: &crate::derived::Derived,
    state: &Arc<AppState>,
) -> Option<Arc<PreviewPort>> {
    match derived.projections() {
        Ok(projections) => Some(Arc::new(PreviewPort {
            projections: Mutex::new(projections),
            state: Arc::downgrade(state),
            requests: AtomicU64::new(0),
            documents_asked: AtomicU64::new(0),
            documents_answered: AtomicU64::new(0),
            time_requests: AtomicU64::new(0),
            total_millis: AtomicU64::new(0),
        })),
        Err(error) => {
            tracing::error!("the previews projection did not open: {error}");
            None
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl PreviewPort {
    fn publish(&self, millis: u64) {
        let total = self.total_millis.fetch_add(millis, Ordering::Relaxed) + millis;
        if let Some(state) = self.state.upgrade()
            && let Ok(mut slot) = state.previews.lock()
        {
            *slot = serde_json::json!({
                "requests": self.requests.load(Ordering::Relaxed),
                "documents_asked": self.documents_asked.load(Ordering::Relaxed),
                "documents_answered": self.documents_answered.load(Ordering::Relaxed),
                "time_requests": self.time_requests.load(Ordering::Relaxed),
                "total_millis": total,
                "last_millis": millis,
            });
        }
    }
}

impl PreviewService for PreviewPort {
    fn previews(&self, query: &wire::PreviewQuery) -> Result<wire::PreviewResponse, String> {
        let started = std::time::Instant::now();
        let found = self
            .projections
            .lock()
            .map_err(|_| "the previews projection lock was poisoned".to_owned())?
            .previews(&query.documents, query.nodes)
            .map_err(|e| e.to_string())?;
        let previews: Vec<wire::DocumentPreview> = found
            .into_iter()
            .map(|preview| wire::DocumentPreview {
                document: preview.document,
                revision: hex(&preview.revision),
                modified_at: preview.modified_at,
                nodes: preview
                    .nodes
                    .into_iter()
                    .map(|node| wire::PreviewNode {
                        depth: node.depth,
                        kind: node.kind,
                        text: node.text,
                        heading: node.heading,
                        list_style: node.list_style,
                        done: node.done,
                        blob: node.blob,
                        mime: node.mime,
                        place: node.place.map(|p| wire::NodePlace {
                            x: p.x,
                            y: p.y,
                            w: p.w,
                            h: p.h,
                        }),
                    })
                    .collect(),
            })
            .collect();
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.documents_asked
            .fetch_add(query.documents.len() as u64, Ordering::Relaxed);
        self.documents_answered
            .fetch_add(previews.len() as u64, Ordering::Relaxed);
        let millis = started.elapsed().as_millis() as u64;
        tracing::debug!(
            target: "koru_previews",
            asked = query.documents.len(),
            answered = previews.len(),
            millis,
            "previews answered"
        );
        self.publish(millis);
        Ok(wire::PreviewResponse {
            previews,
            projected: true,
        })
    }

    fn modified_times(
        &self,
        query: &wire::ModifiedTimesQuery,
    ) -> Result<wire::ModifiedTimesResponse, String> {
        let started = std::time::Instant::now();
        let times = self
            .projections
            .lock()
            .map_err(|_| "the previews projection lock was poisoned".to_owned())?
            .modified_times(query.workspace)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(document, modified_at)| wire::ModifiedTime {
                document,
                modified_at,
            })
            .collect::<Vec<_>>();
        self.time_requests.fetch_add(1, Ordering::Relaxed);
        let millis = started.elapsed().as_millis() as u64;
        tracing::debug!(
            target: "koru_previews",
            documents = times.len(),
            millis,
            "modified times answered"
        );
        self.publish(millis);
        Ok(wire::ModifiedTimesResponse {
            times,
            projected: true,
        })
    }
}
