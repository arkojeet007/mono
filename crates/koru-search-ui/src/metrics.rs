// SPDX-License-Identifier: MPL-2.0

//! The surface's own sizes and times.

use std::time::Duration;

use crate::elements;

pub(crate) const HEADER_H: f32 = elements::HEADER_HEIGHT.value;
pub(crate) const FOOTER_H: f32 = elements::FOOTER_HEIGHT.value;
pub(crate) const WARNING_H: f32 = elements::WARNING_HEIGHT.value;
pub const SURFACE_RADIUS: f32 = 10.0;
pub(crate) const READ_POLL: Duration = Duration::from_millis(16);
pub(crate) const LANDING_OPENED_LIMIT: usize = 3;
pub(crate) const RECENT_QUERY_LIMIT: usize = 5;
pub(crate) const RECENT_LIMIT: usize = 5;
