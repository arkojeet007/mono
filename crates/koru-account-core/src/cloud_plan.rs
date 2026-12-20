// SPDX-License-Identifier: MPL-2.0

//! Pure account policy. Adapters gather these inputs in the same transaction as
//! usage, then evaluate again at database time after locks and before commit.
//! A lookup failure is evidence of unavailability, never evidence of Local.

use crate::app_connections::{AppConnectionError, CloudEntitlement};
use crate::subscription::{
    SubscriptionSnapshot, SubscriptionStatus, SubscriptionSummary, current_subscription,
};
use serde::{Deserialize, Serialize};

pub const FREE_BYTES: u64 = 1_000_000_000;
/// Hosted assistant calls a Koru Free account may make per UTC day, across
/// all of its connections. Local MCP is never counted.
pub const FREE_DAILY_TOOL_CALLS: u32 = 500;
pub const PRO_BYTES: u64 = 5_000_000_000;
pub const PLUS_BYTES: u64 = 100_000_000_000;
pub const MAX_TB_BYTES: u64 = 1_000_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudTier {
    Local,
    Free,
    Plus,
    Unbilled,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PurchaseInterval {
    Month,
    Year,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAccessState {
    ReadWrite,
    ReadOnly,
    None,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAccessReason {
    PlusActive,
    TrialActive,
    ComplimentaryActive,
    FreeActive,
    Unbilled,
    CloudNotEnabled,
    EntitlementInactive,
    PolicyUnavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudAllowance {
    Finite {
        base_bytes: u64,
        effective_bytes: u64,
    },
    Unbounded,
    Unavailable,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudPurchase {
    Known {
        manageable: bool,
        status: Option<SubscriptionStatus>,
        interval: Option<PurchaseInterval>,
        available_intervals: Vec<PurchaseInterval>,
    },
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingMode {
    Billed,
    Unbilled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyUnavailable;

/// The account's one Free place, as its row reads in the policy snapshot.
/// Only `Active` grants Free; the other states exist so that a counted but
/// unusable place is never mistaken for "no place" or for access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreePlace {
    Offered,
    Active,
    HeldPlus,
    RemovalPending,
    Released,
}

/// A transaction-local selection, not a cache or a repository port. `purchase`
/// is independent: inability to manage billing cannot revoke known access.
pub struct CloudPlanInput {
    pub billing_mode: BillingMode,
    pub subscription: Result<Option<SubscriptionSummary>, PolicyUnavailable>,
    pub complimentary_until_millis: Result<Option<i64>, PolicyUnavailable>,
    /// `Ok(None)` is a verified absence, and what an unbilled deployment
    /// supplies: it consumes no places.
    pub free_place: Result<Option<FreePlace>, PolicyUnavailable>,
    pub purchase: CloudPurchase,
}

/// The configured price list must include every allowed monthly/yearly price.
/// The existing subscription selector owns cancellation/rebuy conflict rules.
pub fn select_purchase(
    rows: &[SubscriptionSnapshot],
    prices: &[(String, PurchaseInterval)],
    livemode: bool,
    now_millis: i64,
) -> (
    Result<Option<SubscriptionSummary>, PolicyUnavailable>,
    CloudPurchase,
) {
    let rows: Vec<_> = rows
        .iter()
        .filter(|row| row.livemode == livemode && prices.iter().any(|(id, _)| *id == row.price_id))
        .cloned()
        .collect();
    let Ok(selected) = current_subscription(&rows) else {
        return (Err(PolicyUnavailable), CloudPurchase::Unavailable);
    };
    let mut available_intervals = Vec::new();
    for (_, interval) in prices {
        if !available_intervals.contains(interval) {
            available_intervals.push(*interval);
        }
    }
    let purchase = CloudPurchase::Known {
        manageable: selected.is_some(),
        status: selected.map(|s| s.status),
        interval: selected.and_then(|s| {
            prices
                .iter()
                .find(|(id, _)| *id == s.price_id)
                .map(|(_, interval)| *interval)
        }),
        available_intervals,
    };
    (Ok(selected.map(|s| s.summary(true, now_millis))), purchase)
}

/// Hosted assistant calls per UTC day for `tier`: `Some` on Free, `None` (no
/// daily cap) on Plus and unbilled deployments. Notes have no count limit on
/// any plan.
pub const fn daily_tool_calls_for_tier(tier: CloudTier) -> Option<u32> {
    match tier {
        CloudTier::Free => Some(FREE_DAILY_TOOL_CALLS),
        CloudTier::Plus | CloudTier::Unbilled | CloudTier::Local | CloudTier::Unknown => None,
    }
}

/// The next 00:00 UTC strictly after `now_millis`: when a UTC day's count
/// resets.
pub const fn next_utc_midnight_millis(now_millis: i64) -> i64 {
    const DAY: i64 = 86_400_000;
    (now_millis.div_euclid(DAY) + 1) * DAY
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudPlanPolicy {
    pub tier: CloudTier,
    pub allowance: CloudAllowance,
    pub access: CloudAccessState,
    pub reason: CloudAccessReason,
    pub mcp_allowed: Option<bool>,
    pub purchase: CloudPurchase,
    /// Earliest input time boundary, even when another source grants longer.
    pub valid_until_millis: Option<i64>,
    /// Combined access end used only by the legacy Plus/unbilled MCP port.
    pub access_until_millis: Option<i64>,
}

impl CloudPlanPolicy {
    pub fn evaluate(input: &CloudPlanInput, now: i64) -> Self {
        let mut result = Self {
            tier: CloudTier::Unknown,
            allowance: CloudAllowance::Unavailable,
            access: CloudAccessState::Unavailable,
            reason: CloudAccessReason::PolicyUnavailable,
            mcp_allowed: None,
            purchase: input.purchase.clone(),
            valid_until_millis: None,
            access_until_millis: None,
        };
        if input.billing_mode == BillingMode::Unbilled {
            result.tier = CloudTier::Unbilled;
            result.allowance = CloudAllowance::Unbounded;
            result.access = CloudAccessState::ReadWrite;
            result.reason = CloudAccessReason::Unbilled;
            result.mcp_allowed = Some(true);
            return result;
        }
        let (Ok(subscription), Ok(grant), Ok(_place)) = (
            &input.subscription,
            input.complimentary_until_millis,
            input.free_place,
        ) else {
            return result;
        };
        let grant = grant.filter(|end| *end > now);
        let subscription = subscription.clone().map(|s| s.at(now));
        let paid = subscription
            .as_ref()
            .filter(|s| s.cloud_access)
            .and_then(|s| {
                s.paid_through_millis
                    .map(|end| s.cancel_at_millis.map_or(end, |cancel| end.min(cancel)))
            });
        result.valid_until_millis = grant.into_iter().chain(paid).min();
        result.access_until_millis = grant.into_iter().chain(paid).max();
        if result.access_until_millis.is_some() {
            let paid_bytes = subscription
                .as_ref()
                .filter(|s| s.cloud_access)
                .map(|s| s.storage_allowance_bytes)
                .unwrap_or(0);
            let grant_bytes = if grant.is_some() { PLUS_BYTES } else { 0 };
            let allowance_bytes = paid_bytes.max(grant_bytes);
            result.tier = CloudTier::Plus;
            result.allowance = CloudAllowance::Finite {
                base_bytes: allowance_bytes,
                effective_bytes: allowance_bytes,
            };
            result.access = CloudAccessState::ReadWrite;
            result.reason = if grant.is_some() && grant > paid {
                CloudAccessReason::ComplimentaryActive
            } else if subscription
                .as_ref()
                .is_some_and(|s| s.status == SubscriptionStatus::Trialing)
            {
                CloudAccessReason::TrialActive
            } else {
                CloudAccessReason::PlusActive
            };
            result.mcp_allowed = Some(true);
        } else {
            // Every active Koru account includes 1 GB of Cloud file storage,
            // unlimited notes, and hosted MCP access up to a daily number of
            // calls (no separate waitlist or place cap).
            result.tier = CloudTier::Free;
            result.allowance = CloudAllowance::Finite {
                base_bytes: FREE_BYTES,
                effective_bytes: FREE_BYTES,
            };
            result.access = CloudAccessState::ReadWrite;
            result.reason = CloudAccessReason::FreeActive;
            result.mcp_allowed = Some(true);
        }
        result
    }

    /// Fixture only: production Free comes from an active place in the input.
    pub fn fake_free() -> Self {
        Self {
            tier: CloudTier::Free,
            allowance: CloudAllowance::Finite {
                base_bytes: FREE_BYTES,
                effective_bytes: FREE_BYTES,
            },
            access: CloudAccessState::ReadWrite,
            reason: CloudAccessReason::FreeActive,
            mcp_allowed: Some(true),
            purchase: CloudPurchase::Known {
                manageable: false,
                status: None,
                interval: None,
                available_intervals: vec![],
            },
            valid_until_millis: None,
            access_until_millis: None,
        }
    }

    /// The legacy entitlement carrier follows the MCP capability alone, never
    /// the tier: Plus, unbilled and Free with a place carry it; Local does not.
    pub fn mcp_entitlement(&self) -> Result<CloudEntitlement, AppConnectionError> {
        match self.mcp_allowed {
            Some(true) => Ok(CloudEntitlement::Active {
                until_millis: self.access_until_millis,
            }),
            Some(false) => Ok(CloudEntitlement::None),
            None => Err(AppConnectionError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests;
