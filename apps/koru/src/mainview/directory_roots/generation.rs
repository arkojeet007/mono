// SPDX-License-Identifier: MPL-2.0

//! Pure ordering rules for local-directory UI requests. Independent reads do
//! not cancel each other; only a newer request for the same target does.

use koru_api_client::directory_roots::DirectoryTarget;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Catalog,
    Listing(DirectoryTarget),
    Launch(u64),
    Mutation(u64),
    External,
    Index,
}

#[derive(Clone, Debug)]
pub(super) struct Ticket {
    order: u64,
    epoch: u64,
    pub kind: Kind,
}

impl Ticket {
    #[cfg(test)]
    pub fn is_mutation(&self) -> bool {
        matches!(self.kind, Kind::Mutation(_))
    }

    pub fn launch(&self) -> Option<u64> {
        match self.kind {
            Kind::Launch(id) | Kind::Mutation(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Generations {
    serial: u64,
    epoch: u64,
    launch: Option<u64>,
    launch_order: Option<u64>,
    catalog: Option<(u64, u64)>,
    listings: Vec<(DirectoryTarget, u64)>,
}

impl Generations {
    fn next(&mut self) -> u64 {
        self.serial = self
            .serial
            .checked_add(1)
            .expect("directory UI request counter exhausted");
        self.serial
    }

    pub fn begin_launch(&mut self) -> u64 {
        let id = self.next();
        self.launch = Some(id);
        self.launch_order = None;
        id
    }

    pub fn presentation_id(&mut self) -> u64 {
        self.next()
    }

    pub fn cancel_launch(&mut self) {
        self.launch = None;
        self.launch_order = None;
    }

    pub fn launch_is_current(&self, id: u64) -> bool {
        self.launch == Some(id)
    }

    pub fn active_launch(&self) -> Option<u64> {
        self.launch
    }

    pub fn workspace_changed(&mut self) {
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("directory UI workspace counter exhausted");
        self.listings.clear();
    }

    pub fn issue(&mut self, kind: Kind) -> Ticket {
        let order = self.next();
        if matches!(kind,Kind::Launch(id)|Kind::Mutation(id) if self.launch_is_current(id)) {
            self.launch_order = Some(order);
        }
        if let Kind::Listing(target) = &kind {
            self.listings.retain(|(key, _)| key != target);
            self.listings.push((target.clone(), order));
        }
        Ticket {
            order,
            epoch: self.epoch,
            kind,
        }
    }

    /// Whether presentation or an error still belongs to the current UI.
    /// A mutation acknowledgement may still update catalog truth when false;
    /// its caller must separately use `accept_snapshot`, then skip navigation.
    pub fn is_current(&self, ticket: &Ticket) -> bool {
        match &ticket.kind {
            Kind::Catalog => self.catalog.is_none_or(|(_, order)| ticket.order >= order),
            Kind::Listing(target) => {
                ticket.epoch == self.epoch
                    && self
                        .listings
                        .iter()
                        .any(|(key, order)| key == target && *order == ticket.order)
            }
            Kind::Launch(id) | Kind::Mutation(id) => {
                self.launch_is_current(*id) && self.launch_order == Some(ticket.order)
            }
            Kind::External | Kind::Index => ticket.epoch == self.epoch,
        }
    }

    /// One reducer for every variant carrying a registry snapshot. Structural
    /// revision wins first; equal revisions use request order because catalog
    /// lifecycle transitions deliberately do not alter the root revision.
    pub fn accept_snapshot(&mut self, ticket: &Ticket, revision: u64) -> bool {
        if let Some((current, order)) = self.catalog {
            if revision < current || (revision == current && ticket.order < order) {
                return false;
            }
        }
        let order = self
            .catalog
            .map_or(ticket.order, |(_, old)| old.max(ticket.order));
        self.catalog = Some((revision, order));
        true
    }

    pub fn invalidate_root(&mut self, root: koru_store_core::ids::DirectoryRootId) {
        self.listings.retain(|(target, _)| target.root != root);
    }
}

#[cfg(test)]
mod tests;
