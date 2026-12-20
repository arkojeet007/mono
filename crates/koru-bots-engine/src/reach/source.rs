// SPDX-License-Identifier: MPL-2.0
//! Reconstruct the first launch from accepted rows. Recovered deliveries
//! keep their recorded workspace and can only lose reach if proof is gone.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refusal {
    Untraced,
    Unavailable(Uuid),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decision {
    Run(Option<Task>),
    Refuse(Refusal),
}

pub(crate) fn decision(
    c: &Connection,
    bot: Uuid,
    obligation: &str,
    proof: Option<&ProfileWorkspaces>,
) -> Result<Decision, Error> {
    classify(c, bot, obligation, Check::Live(proof))
}

enum Check<'a> {
    Live(Option<&'a ProfileWorkspaces>),
    /// Negative filter only. A matching message still needs a live proof.
    Candidate,
}

pub(crate) fn candidate(
    c: &Connection,
    bot: Uuid,
    obligation: &str,
    running: Task,
) -> Result<bool, Error> {
    Ok(classify(c, bot, obligation, Check::Candidate)? == Decision::Run(Some(running)))
}

fn classify(
    c: &Connection,
    bot: Uuid,
    obligation: &str,
    check: Check<'_>,
) -> Result<Decision, Error> {
    let (workspace, globals, thread, message, sender, published): (
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        bool,
    ) = c.query_row(
        "SELECT json_extract(CAST(m.payload AS TEXT),'$.workspace'),
         CASE WHEN json_type(CAST(m.payload AS TEXT),'$.global_recipients')='array'
          THEN json_extract(CAST(m.payload AS TEXT),'$.global_recipients') END,
         o.thread,m.id,m.sender,m.state='published'
         FROM obligations o JOIN messages m ON m.id=o.message WHERE o.id=?1 AND o.bot=?2",
        params![obligation, bot.to_string()],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;
    let bot_row = Bot::read(c, bot)?;
    let prior: Option<Vec<u8>> = c
        .query_row(
            "SELECT t.details FROM delivery_obligations x JOIN deliveries d ON x.delivery=d.id
         JOIN turns t ON t.id=d.turn WHERE x.obligation=?1 AND d.state<>'rejected'
         ORDER BY t.generation DESC LIMIT 1",
            [obligation],
            |r| r.get(0),
        )
        .optional()?;
    let recorded = prior.as_deref().map(Task::details).transpose()?;
    if !bot_row.global && workspace.is_none() && recorded.flatten().is_none() {
        return Ok(Decision::Run(None));
    }
    let home = bot_row.home()?;
    let explicit = workspace
        .as_deref()
        .map(|id| Uuid::parse_str(id).map_err(|_| Error::SchemaTooNew))
        .transpose()?;
    let request = match recorded {
        Some(t) => t.map_or(home, |t| t.workspace),
        None => explicit.unwrap_or(home),
    };
    if !bot_row.global && request != home {
        return Ok(Decision::Refuse(Refusal::Unavailable(request)));
    }
    if !bot_row.global {
        return Ok(Decision::Run(None));
    }
    if let Check::Live(proof) = check {
        let proof = proof.ok_or(Error::NotAllowed)?;
        if !proof.homes.contains(&home) || proof.profile.is_nil() {
            return Ok(Decision::Refuse(Refusal::Unavailable(request)));
        }
        if !proof.homes.contains(&request) {
            return Ok(Decision::Refuse(Refusal::Untraced));
        }
    }
    // A partially decoded list is never enough. Missing, malformed or
    // duplicate recipients cannot promote a former local recipient.
    let listed = explicit.is_some()
        && globals
            .and_then(|s| serde_json::from_str::<Vec<Uuid>>(&s).ok())
            .is_some_and(|ids| {
                ids.contains(&bot)
                    && ids.iter().all(|id| !id.is_nil())
                    && ids.iter().collect::<std::collections::BTreeSet<_>>().len() == ids.len()
            });
    // Recovery can only narrow the recorded ceiling. A deleted dispatch
    // or a missing recipient list can no longer prove an earlier wide task.
    let wide = recorded.is_none_or(|previous| previous.is_some_and(Task::wide))
        && listed
        && sender != "routine"
        && wide_source(c, &thread, &message, &sender, bot, request, published)?;
    Ok(Decision::Run(Some(Task {
        workspace: request,
        reach: if wide {
            Reach::Profile
        } else {
            Reach::Workspace
        },
    })))
}

fn wide_source(
    c: &Connection,
    thread: &str,
    message: &str,
    sender: &str,
    bot: Uuid,
    workspace: Uuid,
    published: bool,
) -> Result<bool, Error> {
    let details: Option<Vec<u8>> = if published {
        // A single side-thread reply wakes the original asking turn.
        c.query_row("SELECT t.details FROM obligations o JOIN bot_dispatches d ON d.message=o.message
            JOIN turns t ON t.id=d.origin_turn AND t.bot=d.sender WHERE o.answered_by=?1 AND d.sender=?2
            AND d.origin_thread=?3 AND o.bot=d.recipient ORDER BY t.generation LIMIT 1",
            params![message,bot.to_string(),thread],|r|r.get(0)).optional()?
    } else {
        let person: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM participants WHERE thread=?1
            AND participant=?2 AND kind='person')",
            params![thread, sender],
            |r| r.get(0),
        )?;
        if person {
            // A disconnected answer enqueued by the question transaction
            // continues the task. A model-supplied reference grants nothing.
            let source:Option<Vec<u8>>=c.query_row(
                "SELECT t.details FROM questions q JOIN turns t ON t.id=q.turn
                 WHERE t.thread=?1 AND t.bot=?2 AND json_extract(CAST(q.answer AS TEXT),'$.message')=?3",
                 params![thread,bot.to_string(),message],|r|r.get(0)).optional()?;
            if source.is_none() {
                return Ok(true);
            }
            source
        } else {
            c.query_row("SELECT t.details FROM bot_dispatches d JOIN turns t ON t.id=d.origin_turn AND t.bot=d.sender
                WHERE d.message=?1 AND d.sender=?2 AND d.recipient=?3",
                params![message,sender,bot.to_string()],|r|r.get(0)).optional()?
        }
    };
    Ok(details
        .as_deref()
        .map(Task::details)
        .transpose()?
        .flatten()
        .is_some_and(|t| t.workspace == workspace && t.wide()))
}
