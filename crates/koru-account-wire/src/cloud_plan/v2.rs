// SPDX-License-Identifier: MPL-2.0

//! `cloud-plan-v2`: the account's plan, its storage usage with **stored**
//! and **reserved** bytes kept apart (headroom derived once, here), and Koru
//! Free's daily hosted assistant calls. V1 is frozen; a v2 reader that gets
//! 404 from an older server reads V1 and shows the assistant count as
//! unavailable, never as 0.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanContractV2 {
    #[serde(rename = "cloud-plan-v2")]
    V2,
}

/// What `stored_bytes` counts. Free moves to `files-and-documents-v1` when
/// its notes start counting; readers accept both from the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageAlgorithm {
    #[serde(rename = "files-plain-v0")]
    FilesPlainV0,
    #[serde(rename = "files-and-documents-v1")]
    FilesAndDocumentsV1,
}

object!(UsageV2 { state: UsageState, reason: Option<UsageReason>, algorithm: StorageAlgorithm, generation: Option<ReadUuid>, stored_bytes: Option<Decimal>, reserved_bytes: Option<Decimal>, total_bytes: Option<Decimal>, headroom_bytes: Option<Decimal> });
impl Validate for UsageV2 {
    fn validate(&self) -> Result<(), &'static str> {
        let valid = match self.state {
            UsageState::Known => {
                self.reason.is_none()
                    && self.generation.is_some()
                    && self.stored_bytes.is_some()
                    && self.reserved_bytes.is_some()
            }
            UsageState::Unknown => {
                self.reason.is_some()
                    && self.generation.is_some()
                    && self.reserved_bytes.is_some()
                    && self.stored_bytes.is_none()
                    && self.headroom_bytes.is_none()
            }
            UsageState::Building => {
                self.reason.is_none()
                    && self.generation.is_none()
                    && self.stored_bytes.is_none()
                    && self.headroom_bytes.is_none()
            }
        };
        if valid {
            Ok(())
        } else {
            Err("inconsistent usage")
        }
    }
}

// Koru Free's hosted assistant calls today (UTC). `used` is at most
// `limit`: refused calls keep counting on the server, and are not shown.
object!(AssistantCallsV2 {
    used: Decimal,
    limit: Decimal,
    resets_at_millis: Decimal
});
impl Validate for AssistantCallsV2 {
    fn validate(&self) -> Result<(), &'static str> {
        if self.used <= self.limit {
            Ok(())
        } else {
            Err("assistant calls over their limit")
        }
    }
}

object!(CloudPlanResponseV2 { contract: PlanContractV2, revision: Decimal, policy_revision: Decimal, evaluated_at_millis: Decimal, valid_until_millis: Option<Decimal>, policy: PolicyV1, usage: UsageV2, assistant_calls: Option<AssistantCallsV2> });
impl Validate for CloudPlanResponseV2 {
    fn validate(&self) -> Result<(), &'static str> {
        if self
            .valid_until_millis
            .is_some_and(|until| until <= self.evaluated_at_millis)
        {
            return Err("expired policy snapshot");
        }
        let total = match self.policy.allowance {
            AllowanceV1::Finite {
                effective_bytes, ..
            } => Some(effective_bytes),
            _ => None,
        };
        if self.usage.total_bytes != total {
            return Err("allowance does not match usage total");
        }
        if self.usage.state == UsageState::Known {
            let stored = self.usage.stored_bytes.ok_or("missing stored bytes")?;
            let reserved = self.usage.reserved_bytes.ok_or("missing reserved bytes")?;
            if self.usage.headroom_bytes != headroom(total, stored, reserved) {
                return Err("invalid headroom");
            }
        }
        if self.assistant_calls.is_some() != (self.policy.tier == CloudTier::Free) {
            return Err("assistant calls are Koru Free's alone");
        }
        if self
            .assistant_calls
            .as_ref()
            .is_some_and(|calls| calls.resets_at_millis <= self.evaluated_at_millis)
        {
            return Err("assistant calls already reset");
        }
        Ok(())
    }
}

/// What may still be stored: the allowance less what is stored and what is
/// held for uploads in flight, never below zero. `None` without a finite
/// allowance.
pub fn headroom(total: Option<Decimal>, stored: Decimal, reserved: Decimal) -> Option<Decimal> {
    total.map(|total| {
        Decimal(
            total
                .get()
                .saturating_sub(stored.get())
                .saturating_sub(reserved.get())
                .max(0),
        )
    })
}

#[cfg(test)]
mod tests;
