// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{Notice, Source};

#[test]
fn assignment_instructions_respect_installation_debug_and_bundled_precedence() {
    let install = Path::new("install");
    let installed = install.join(ASSIGNED_RELATIVE_PATH);
    let source = Path::new(ASSIGNED_SOURCE_PATH);
    let first = resolve_with(install, Some(source), |path| {
        assert_eq!(path, installed);
        Ok("  edited instructions  ".into())
    });
    assert_eq!(first.text, "  edited instructions  ");
    let debug = resolve_with(install, Some(source), |path| {
        if path == source {
            Ok("development".into())
        } else {
            Err(Fault::Missing)
        }
    });
    assert_eq!(debug.text, "development");
    let fallback = resolve_with(install, None, |path| {
        assert_eq!(path, installed);
        Err(Fault::Missing)
    });
    assert_eq!(fallback.source, Source::Bundled);
    assert_eq!(fallback.text, ASSIGNED_BUNDLED);
    assert_eq!(fallback.notice, None);
    let invalid = resolve_with(install, Some(source), |path| {
        assert_eq!(path, installed);
        Err(Fault::Rejected(Notice::Unreadable))
    });
    assert_eq!(invalid.text, ASSIGNED_BUNDLED);
    assert_eq!(invalid.notice, Some(Notice::Unreadable));
}
