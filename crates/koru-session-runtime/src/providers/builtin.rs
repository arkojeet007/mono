// SPDX-License-Identifier: MPL-2.0

use super::{AcpFactory, AcpRoute, CodexFactory, ManagedProviderRegistry};
use crate::AttachmentPathResolver;
use std::sync::Arc;

/// The same reviewed provider registrations for every process that directly
/// owns managed providers. Constructing the table performs no discovery or I/O.
pub fn builtin_providers(paths: Arc<dyn AttachmentPathResolver>) -> ManagedProviderRegistry {
    builtin_providers_inner(paths, None)
}

/// [`builtin_providers`] wired to managed accounts so readiness probes and
/// model/command discovery authenticate with the device's signed-in managed
/// accounts rather than only the OS default home.
pub fn builtin_providers_with_accounts(
    paths: Arc<dyn AttachmentPathResolver>,
    accounts: koru_agent_accounts::Accounts,
) -> ManagedProviderRegistry {
    builtin_providers_inner(paths, Some(accounts))
}

fn builtin_providers_inner(
    paths: Arc<dyn AttachmentPathResolver>,
    accounts: Option<koru_agent_accounts::Accounts>,
) -> ManagedProviderRegistry {
    let mut registry = ManagedProviderRegistry::default();
    let mut codex = CodexFactory::new(paths.clone());
    if let Some(accounts) = accounts.clone() {
        codex = codex.with_accounts(accounts);
    }
    registry
        .register(koru_session_profiles::CODEX_REGISTRATION, Arc::new(codex))
        .expect("built-in provider registrations are valid and unique");
    for (registration, route) in [
        (
            koru_session_profiles::CLAUDE_REGISTRATION,
            AcpRoute::claude_code(),
        ),
        (
            koru_session_profiles::OPENCODE_REGISTRATION,
            AcpRoute::opencode(),
        ),
        (koru_session_profiles::KIMI_REGISTRATION, AcpRoute::kimi()),
        (koru_session_profiles::GROK_REGISTRATION, AcpRoute::grok()),
        (
            koru_session_profiles::ANTIGRAVITY_REGISTRATION,
            AcpRoute::antigravity(),
        ),
        (koru_session_profiles::DEVIN_REGISTRATION, AcpRoute::devin()),
        (
            koru_session_profiles::COPILOT_REGISTRATION,
            AcpRoute::copilot(),
        ),
        (koru_session_profiles::QWEN_REGISTRATION, AcpRoute::qwen()),
        (koru_session_profiles::MUSE_REGISTRATION, AcpRoute::muse()),
    ] {
        let mut factory = AcpFactory::new(route, paths.clone());
        if let Some(accounts) = accounts.clone() {
            factory = factory.with_accounts(accounts);
        }
        registry
            .register(registration, Arc::new(factory))
            .expect("built-in provider registrations are valid and unique");
    }
    registry
}

#[cfg(test)]
mod tests;
