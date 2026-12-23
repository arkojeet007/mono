// SPDX-License-Identifier: MPL-2.0

//! On-demand support report. Never copy a database, transcript, provider
//! output or configuration into the download. Only closed categories and
//! numeric measurements can cross this boundary.
use super::{MainView, file_preview};
use koru_ai_core::bots::BotId;
use koru_i18n::{Key, t};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

fn suggested_filename(bot_name: &str) -> String {
    let name = koru_ai_core::attachments::sanitize_file_name(bot_name);
    // Leave room for the suffix on filesystems with a 255-byte component limit.
    let end = name.floor_char_boundary(230.min(name.len()));
    format!("{}-koru-bot-diagnostics.json", &name[..end])
}

fn recent(db: &Connection, bot: BotId) -> rusqlite::Result<Vec<Value>> {
    let mut query = db.prepare(
        "SELECT t.created_at_ms,
                CASE WHEN r.thread IS NOT NULL THEN 'room'
                     WHEN h.kind IN ('main','routine','conversation') THEN h.kind
                     ELSE 'other' END,
                CASE WHEN t.state IN ('answered','interrupted','stopped','running','queued')
                     THEN t.state ELSE 'other' END,
                CASE WHEN json_extract(t.details,'$.setup_failure') IS NULL THEN NULL
                     WHEN json_extract(t.details,'$.setup_failure') IN
                         ('provider','context','timeout','signin','capacity','permission','model',
                          'configuration','missing_executable','provider_version','provider_timeout',
                          'provider_handshake','provider_exited','model_unavailable',
                          'reasoning_rejected','input','retirement','unsupported',
                          'memory_in_trash','authentication_required','run_ended',
                          'rate_limited','quota_exceeded','provider_overloaded')
                     THEN json_extract(t.details,'$.setup_failure') ELSE 'other' END,
                CAST(json_extract(t.details,'$.run_stats.active_ms') AS INTEGER)
         FROM turns t LEFT JOIN threads h ON h.id=t.thread
         LEFT JOIN room_floor r ON r.thread=t.thread
         WHERE t.bot=?1 ORDER BY t.created_at_ms DESC, t.id DESC LIMIT 100",
    )?;
    query
        .query_map([bot.as_uuid().to_string()], |r| {
            Ok(json!({
                "started_at_ms": r.get::<_, i64>(0)?,
                "channel": r.get::<_, String>(1)?,
                "state": r.get::<_, String>(2)?,
                "setup_failure": r.get::<_, Option<String>>(3)?,
                "active_ms": r.get::<_, Option<i64>>(4)?,
            }))
        })?
        .collect()
}

impl MainView {
    pub(super) fn download_bot_diagnostics(&mut self, bot: BotId) -> bool {
        if cfg!(test) || self.bot_diagnostic_save.is_some() {
            return false;
        }
        let Some(row) = self.explore.bots().menu_row(bot) else {
            return false;
        };
        let Some(root) = crate::search::gateway_root().or_else(koru_channel::channel_root) else {
            return false;
        };
        let provider = match row.provider.as_str() {
            known @ ("grok" | "claude" | "codex" | "opencode" | "gemini" | "antigravity"
            | "kimi" | "devin") => known,
            _ => "other",
        };
        let mut report = json!({
            "format": "koru-bot-diagnostics-v1",
            "version": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
            "provider": provider,
            "placement": self.explore.bots().placement(bot).map(|badge| format!("{badge:?}")),
            "paused": row.paused,
            "archived": row.archived,
            "failed_starts": row.summary.as_ref().map(|s| s.failed_starts),
            "last_activity_ms": row.summary.as_ref().map(|s| s.active_at_ms),
        });
        let Some(destination) = koru_workspace_host::dialogs::pick_save_file(
            t(crate::format::lang(), Key::BotsDownloadDiagnostics),
            &suggested_filename(&row.name),
            &[koru_workspace_host::dialogs::FileFilter {
                name: "JSON",
                extensions: &["json"],
            }],
            None,
            None,
        ) else {
            return true;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.bot_diagnostic_save = Some(rx);
        // Keep the picker on the UI thread and all database/file I/O off it.
        // If spawning fails the disconnected receiver shows the save failure.
        let _ = std::thread::Builder::new()
            .name("bot-diagnostics".into())
            .spawn(move || {
                let history = Connection::open_with_flags(
                    root.join("bots/engine.db"),
                    OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .and_then(|db| recent(&db, bot));
                report["recent_turns"] = match history {
                    Ok(rows) => Value::Array(rows),
                    Err(_) => Value::String("unavailable".into()),
                };
                let result = serde_json::to_vec_pretty(&report)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| {
                        koru_workspace_host::export::write_bundle(&destination, &bytes)
                            .map_err(|e| e.to_string())
                    });
                let _ = tx.send(result.map(|()| destination));
            });
        true
    }

    pub(super) fn maintain_bot_diagnostic_save(&mut self) -> bool {
        let Some(result) = file_preview::poll_save(&mut self.bot_diagnostic_save) else {
            return false;
        };
        let lang = crate::format::lang();
        let path = match result {
            Ok(path) => path,
            Err(_) => {
                return koru_workspace_host::View::show_notice(
                    self,
                    t(lang, Key::AssignmentArtifactSaveFailed).into(),
                );
            }
        };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.toast = Some((
            koru_ui::Toast::new(
                t(lang, Key::BotsDiagnosticsSaved).into(),
                None,
                std::time::Instant::now(),
            )
            .with_line(
                name,
                vec![
                    t(lang, Key::AiFileLinkOpen),
                    t(lang, koru_ai_ui::reveal_label_key()),
                ],
            ),
            super::ToastPayload::SavedDiagnostics(path),
        ));
        true
    }
}

#[cfg(test)]
mod tests;
