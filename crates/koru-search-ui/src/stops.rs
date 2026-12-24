// SPDX-License-Identifier: MPL-2.0

//! **Where the keyboard can be.** One ordered list of lines, the order they
//! are drawn in: the up and down arrows walk the lines, left and right walk a
//! line that holds more than one thing.

use crate::*;

/// Something the keyboard can be on and `↵` can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Words no chat took.
    NotSent(usize),
    /// A pinned chip.
    Pin(usize),
    /// Something to start.
    New(NewItem),
    /// Something opened before.
    Recent(usize),
    /// A file on disk opened before, after what the gateway remembers.
    RecentFile(usize),
    /// A place of the host's, before what was found.
    Leading(usize),
    /// A result, or a document opened lately.
    Hit(usize),
    /// A command or a settings page, after what was found.
    Trailing(usize),
    /// A match in the workspace's folders on disk.
    Folder(usize),
    /// Something the typed words can become.
    Create(usize),
    /// Something a pasted thing can become.
    Pasted(PastedRow),
    /// A search made before.
    RecentQuery(usize),
}

impl LauncherSurface {
    /// The stops, line by line from the top.
    pub(crate) fn lines(&self) -> Vec<Vec<Stop>> {
        let each = |count: usize, stop: fn(usize) -> Stop| (0..count).map(move |at| vec![stop(at)]);
        if self.needs_profile() || self.progress.is_some() {
            return Vec::new();
        }
        if self.pasted.is_some() {
            let rows = self.pasted_rows().into_iter();
            return rows.map(|row| vec![Stop::Pasted(row)]).collect();
        }
        if !self.query.is_empty() {
            return each(self.leading.len(), Stop::Leading)
                .chain(each(self.page.hits.len(), Stop::Hit))
                .chain(each(self.trailing.len(), Stop::Trailing))
                .chain(each(self.directory_hits().len(), Stop::Folder))
                .chain(each(self.create_count(), Stop::Create))
                .collect();
        }
        let mut lines: Vec<_> = each(self.not_sent.len(), Stop::NotSent).collect();
        if !self.pinned.is_empty() {
            lines.push((0..self.pinned.len()).map(Stop::Pin).collect());
        }
        lines.extend(
            self.tiles()
                .chunks(2)
                .map(|line| line.iter().copied().map(Stop::New).collect()),
        );
        lines.extend(each(self.shown_recents().len(), Stop::Recent));
        lines.extend(each(self.shown_directory_recents().len(), Stop::RecentFile));
        lines.extend(each(self.landing_opened_count(), Stop::Hit));
        lines.extend(each(self.recent_query_count(), Stop::RecentQuery));
        lines
    }

    /// Where the keyboard is: where it was put, while that is still there, and
    /// otherwise on the first thing that is neither a pin nor an old search. A
    /// place that went away leaves it on the last one of its kind.
    pub(crate) fn current_stop(&self) -> Option<Stop> {
        let lines = self.lines();
        let mut stops = lines.iter().flatten().copied();
        if let Some(chosen) = self.selected {
            if stops.clone().any(|stop| stop == chosen) {
                return Some(chosen);
            }
            if let Stop::Hit(_) = chosen
                && let Some(last) = stops
                    .clone()
                    .filter(|stop| matches!(stop, Stop::Hit(_)))
                    .last()
            {
                return Some(last);
            }
        }
        stops.find(|stop| !matches!(stop, Stop::Pin(_) | Stop::RecentQuery(_)))
    }

    /// The result the keyboard is on, if it is on one.
    pub(crate) fn selected_hit(&self) -> Option<usize> {
        match self.current_stop() {
            Some(Stop::Hit(at)) => Some(at),
            _ => None,
        }
    }

    /// Put the keyboard back at the top, over a list starting again.
    pub(crate) fn reset_selection(&mut self) {
        self.selected = None;
        self.scroll = 0.0;
    }

    /// Put the keyboard on `stop` and remember it for a reopen.
    pub(crate) fn select(&mut self, stop: Stop) {
        self.selected = Some(stop);
        if let Some(column) = self
            .lines()
            .iter()
            .filter(|line| line.len() > 1)
            .find_map(|line| line.iter().position(|candidate| *candidate == stop))
        {
            self.column = column;
        }
        self.remember_current_selection();
    }

    /// `delta` lines down, or up for a negative one; the ends hold.
    pub(crate) fn move_selection(&mut self, delta: isize) -> bool {
        let lines = self.lines();
        if lines.is_empty() || (self.query.is_empty() && self.replacing_results()) {
            return false;
        }
        let current = self.current_stop();
        let at = current.and_then(|stop| lines.iter().position(|line| line.contains(&stop)));
        let next = match at {
            Some(at) => at.saturating_add_signed(delta).min(lines.len() - 1),
            None if delta < 0 => lines.len() - 1,
            None => 0,
        };
        let line = &lines[next];
        if at == Some(next) {
            return false;
        }
        self.select(line[self.column.min(line.len() - 1)]);
        self.reveal_selected();
        if delta > 0
            && self
                .selected_hit()
                .is_some_and(|hit| hit.saturating_add(5) >= self.page.hits.len())
        {
            self.load_more();
        }
        if delta > 0
            && let Some(Stop::Folder(at)) = self.selected
            && at.saturating_add(5) >= self.directory_hits().len()
        {
            self.load_more_directories();
        }
        true
    }

    /// `delta` along the line the keyboard is on; from a line of one thing, to
    /// the first line that holds several.
    pub(crate) fn move_along_line(&mut self, delta: isize) -> bool {
        if !self.query.is_empty() {
            return false;
        }
        let lines = self.lines();
        let current = self.current_stop();
        // The pins are one run; the tiles another, read line after line.
        let run = |kind: fn(&Stop) -> bool| -> Vec<Stop> {
            lines.iter().flatten().copied().filter(kind).collect()
        };
        let runs = [
            run(|stop| matches!(stop, Stop::Pin(_))),
            run(|stop| matches!(stop, Stop::New(_))),
        ];
        let here = runs
            .iter()
            .find(|line| current.is_some_and(|stop| line.contains(&stop)));
        let Some(line) = here.or_else(|| runs.iter().find(|line| !line.is_empty())) else {
            return false;
        };
        let at = current.and_then(|stop| line.iter().position(|candidate| *candidate == stop));
        let next = match at {
            Some(at) => at.saturating_add_signed(delta).min(line.len() - 1),
            None if delta < 0 => line.len() - 1,
            None => 0,
        };
        self.select(line[next]);
        self.reveal_selected();
        true
    }
}
