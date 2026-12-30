// SPDX-License-Identifier: MPL-2.0
//! Bot-authored definitions use the live arrival binding and engine receipts.
//! New definitions start on with narrow access; later enable/pause and access changes remain person actions.
//! A Bot may delete its own Routine when the person asks (2026-11-24).
use super::*;
use crate::authority::{Call, Resolution};
use serde_json::{Value, json};

pub fn handles(name: &str) -> bool {
    matches!(
        name,
        "create_routine"
            | "edit_routine"
            | "list_routines"
            | "run_routine"
            | "delete_routine"
            | "set_routine_attention"
            | "show_card"
            | "clear_routine_reviews"
    )
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Mutation {
    RunNow {
        id: Uuid,
        routine: Uuid,
        revision: u32,
    },
    Delete {
        id: Uuid,
        routine: Uuid,
        revision: u32,
    },
    Create {
        id: Uuid,
        expected_bot_revision: u64,
        name: String,
        objective: String,
        recurrence: RecurrenceRule,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    Edit {
        id: Uuid,
        routine: Uuid,
        revision: u32,
        name: String,
        objective: String,
        recurrence: RecurrenceRule,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
}

/// **What a Routine runs as, from a Bot's tool call** (2026-11-26): a
/// model of the Bot's own agent by the name the agent uses, and an effort,
/// each `default` for the agent's own. Neither given is no choice: a new
/// Routine runs as the agent's default, an edited one as it did.
fn run_selection(
    model: Option<String>,
    effort: Option<String>,
) -> Result<Option<crate::routines::RunSelection>, Error> {
    if model.is_none() && effort.is_none() {
        return Ok(None);
    }
    let model = match model.as_deref().map(str::trim) {
        None | Some("") | Some("default") => None,
        Some(name) => Some(
            koru_session_protocol::ModelName::try_from(name.to_owned())
                .map_err(|_| Error::InvalidRequest)?,
        ),
    };
    let effort = match effort.as_deref().map(str::trim) {
        None | Some("") | Some("default") => None,
        Some(level) => Some(
            serde_json::from_value(json!(level.to_ascii_lowercase()))
                .map_err(|_| Error::InvalidRequest)?,
        ),
    };
    Ok(Some(crate::routines::RunSelection { model, effort }))
}

pub(crate) fn metadata(c: &Connection, bot: Uuid) -> Result<(String, String, u64), Error> {
    c.query_row("SELECT b.owner,p.participant,b.revision FROM bots b JOIN threads t ON t.bot=b.id AND t.kind='main' JOIN participants p ON p.thread=t.id AND p.kind='person' WHERE b.id=?1 AND b.lifecycle='active'",[bot.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .optional()?.ok_or(Error::NotAllowed)
}

pub fn execute(
    db: &mut Database,
    identity: &Resolution,
    call: &Call,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Value, Error> {
    let row = messages::turns::turn_row(&db.connection, identity.binding.turn)?;
    if row.2 != "running"
        || row.0 != identity.thread.to_string()
        || row.1 != identity.bot.to_string()
    {
        return Err(Error::StaleTurn);
    }
    let (owner, sender, revision) = metadata(&db.connection, identity.bot)?;
    if call.tool() == "set_routine_attention" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Arguments {
            id: Uuid,
            occurrence: Uuid,
            needs_person: bool,
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        return review::declare(
            db,
            identity.binding.turn,
            identity.bot,
            args.id,
            args.occurrence,
            args.needs_person,
            now,
        );
    }
    if call.tool() == "show_card" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Arguments {
            id: Uuid,
            occurrence: Uuid,
            card: Value,
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        let card: koru_ai_core::bots::ResultCard =
            serde_json::from_value(args.card).map_err(|_| Error::InvalidCard)?;
        card.validate().map_err(|_| Error::InvalidCard)?;
        return review::show_card(
            db,
            identity.binding.turn,
            identity.bot,
            args.id,
            args.occurrence,
            &card,
            now,
        );
    }
    if call.tool() == "clear_routine_reviews" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Arguments {
            id: Uuid,
            #[serde(default)]
            routine: Option<Uuid>,
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        return review::clear_for_bot(
            db,
            &Person { owner, sender },
            args.id,
            identity.bot,
            args.routine,
            now,
        );
    }
    if call.tool() == "list_routines" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Arguments {
            #[serde(default)]
            bot_id: Option<Uuid>,
            after: Option<Uuid>,
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        let target = crate::own_tools::named(&db.connection, identity, args.bot_id, profile)?;
        let bot_revision = if target == identity.bot {
            revision
        } else {
            metadata(&db.connection, target)?.2
        };
        let page = db.routines(&Person { owner, sender }, target, args.after, PAGE_LIMIT)?;
        return Ok(json!({"bot_revision":bot_revision,"items":page.items,"next":page.next}));
    }
    let mut arguments = call.arguments().clone();
    let action = match call.tool() {
        "create_routine" => "create",
        "edit_routine" => "edit",
        "run_routine" => "run_now",
        "delete_routine" => "delete",
        _ => return Err(Error::NotAllowed),
    };
    let object = arguments.as_object_mut().ok_or(Error::InvalidRequest)?;
    if object.contains_key("action") {
        return Err(Error::InvalidRequest);
    }
    object.insert("action".into(), json!(action));
    // The schedule first, on its own: a cron outside the dialect, or a
    // zone that does not exist, is `invalid_schedule`, not a bare refusal
    // the Bot cannot place (2026-11-23).
    if let Some(rule) = object.get("recurrence") {
        serde_json::from_value::<RecurrenceRule>(rule.clone())
            .map_err(|_| Error::InvalidSchedule)?;
    }
    let request: Mutation = serde_json::from_value(arguments).map_err(|_| Error::InvalidRequest)?;
    let (command, change) = match request {
        Mutation::RunNow {
            id,
            routine,
            revision,
        } => (
            id,
            Change::RunNow {
                bot: identity.bot,
                routine,
                revision,
            },
        ),
        Mutation::Delete {
            id,
            routine,
            revision,
        } => (
            id,
            Change::Delete {
                bot: identity.bot,
                routine,
                revision,
            },
        ),
        Mutation::Create {
            id,
            expected_bot_revision,
            name,
            objective,
            recurrence,
            model,
            effort,
        } => (
            id,
            Change::Create {
                importance: Default::default(),
                bot: identity.bot,
                expected_bot_revision,
                name,
                objective,
                recurrence,
                documents: vec![],
                selection: run_selection(model, effort)?,
            },
        ),
        Mutation::Edit {
            id,
            routine,
            revision,
            name,
            objective,
            recurrence,
            model,
            effort,
        } => (
            id,
            Change::Edit {
                bot: identity.bot,
                routine,
                revision,
                name,
                objective,
                recurrence,
                selection: run_selection(model, effort)?,
            },
        ),
    };
    if command.is_nil() || encode(&change)?.len() > crate::person::MAX_COMMAND_BYTES {
        return Err(Error::InvalidRequest);
    }
    #[cfg(all(windows, feature = "cloud-bot-preview", not(test)))]
    let _placement = crate::cloud_route::local(db.root.as_deref(), change.bot(), command)?;
    let subject = format!("bot:{}:{}", identity.bot, identity.thread);
    let digest = messages::receipts::digest(call.tool(), call.arguments())?;
    let tx = db.connection.transaction()?;
    if let Some(answer) = messages::receipts::find::<Value>(&tx, &subject, command, &digest)? {
        return Ok(answer);
    }
    let changed = control::apply(&tx, &owner, &sender, command, &change, now)?;
    let answer = if call.tool() == "run_routine" {
        serde_json::to_value(changed).map_err(|_| Error::InvalidRequest)?
    } else {
        json!({"routine":changed.routine})
    };
    messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}
