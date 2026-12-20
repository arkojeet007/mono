// SPDX-License-Identifier: MPL-2.0
//! **Seen lists** (Steven, 2026-11-25): what a Bot's Routines have already
//! reported — handles, post ids, links — kept by name, so a run reports only
//! what is new. Not Memory: Memory holds facts the person reads, never a
//! progress log.
//!
//! The one operation that matters is [`mark`]: it records items and answers
//! only those that were not there, in one step, so two overlapping runs can
//! never both report the same item. Lists belong to the Bot, so its Routines
//! can share one. The person can read a list and change it.
use crate::{
    Database, Error,
    authority::{Call, Resolution},
    messages::{self, Person},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// A list keeps at most this many items; past it the oldest go.
pub const LIST_CAP: usize = 2000;
/// A Bot keeps at most this many lists.
pub const LISTS_PER_BOT: usize = 32;
/// Characters in a list's name.
pub const NAME_MAX: usize = 64;
/// Characters in one item.
pub const ITEM_MAX: usize = 200;
/// Items in one call of the Bot's.
pub const ITEMS_PER_CALL: usize = 100;
/// Items in one page of `list_seen`.
const PAGE: usize = 200;

/// One of a Bot's lists, as the person sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct List {
    pub name: String,
    pub count: u64,
    pub updated_at_ms: i64,
}

/// A list's items, oldest first, as the person edits them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Items {
    pub list: String,
    pub items: Vec<String>,
}

/// One lexicographic page of items from a seen list, shared by Bot and Person
/// `list_seen` queries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Page {
    pub list: String,
    pub items: Vec<String>,
    pub next: Option<String>,
}

/// What the person's edit did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Edited {
    pub added: u64,
    pub removed: u64,
}

pub fn handles(name: &str) -> bool {
    matches!(name, "mark_seen" | "list_seen" | "forget_seen")
}

fn name(list: &str) -> Result<&str, Error> {
    let list = list.trim();
    if list.is_empty() || list.chars().count() > NAME_MAX || list.chars().any(char::is_control) {
        return Err(Error::InvalidRequest);
    }
    Ok(list)
}

/// The items, trimmed, each once, in the order given.
fn items(items: &[String], most: usize) -> Result<Vec<String>, Error> {
    if items.len() > most {
        return Err(Error::InvalidRequest);
    }
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let item = item.trim();
        if item.is_empty() || item.chars().count() > ITEM_MAX || item.chars().any(char::is_control)
        {
            return Err(Error::InvalidRequest);
        }
        if !out.iter().any(|seen| seen == item) {
            out.push(item.to_owned());
        }
    }
    Ok(out)
}

/// **Record items, answer the new ones** — the heart of a seen list. A list
/// that does not exist yet is made, unless the Bot already keeps its most.
pub(crate) fn mark(
    c: &Connection,
    bot: Uuid,
    list: &str,
    items: &[String],
    now: i64,
) -> Result<Vec<String>, Error> {
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM seen_items WHERE bot=?1 AND list=?2)",
        params![bot.to_string(), list],
        |r| r.get(0),
    )?;
    if !exists {
        let lists: usize = c.query_row(
            "SELECT count(DISTINCT list) FROM seen_items WHERE bot=?1",
            [bot.to_string()],
            |r| r.get(0),
        )?;
        if lists >= LISTS_PER_BOT {
            return Err(Error::InvalidRequest);
        }
    }
    let mut new = Vec::new();
    for item in items {
        if c.execute(
            "INSERT OR IGNORE INTO seen_items(bot,list,item,added_at_ms) VALUES (?1,?2,?3,?4)",
            params![bot.to_string(), list, item, now],
        )? == 1
        {
            new.push(item.clone());
        }
    }
    // The newest stay (within one moment, by the item itself).
    c.execute(
        "DELETE FROM seen_items WHERE bot=?1 AND list=?2 AND item IN
         (SELECT item FROM seen_items WHERE bot=?1 AND list=?2
          ORDER BY added_at_ms DESC, item DESC LIMIT -1 OFFSET ?3)",
        params![bot.to_string(), list, LIST_CAP as i64],
    )?;
    Ok(new)
}

fn forget(c: &Connection, bot: Uuid, list: &str, items: &[String]) -> Result<u64, Error> {
    let mut removed = 0;
    for item in items {
        removed += c.execute(
            "DELETE FROM seen_items WHERE bot=?1 AND list=?2 AND item=?3",
            params![bot.to_string(), list, item],
        )? as u64;
    }
    Ok(removed)
}

fn lists(c: &Connection, bot: Uuid) -> Result<Vec<List>, Error> {
    Ok(c.prepare(
        "SELECT list,count(*),max(added_at_ms) FROM seen_items WHERE bot=?1 GROUP BY list ORDER BY list",
    )?
    .query_map([bot.to_string()], |r| {
        Ok(List {
            name: r.get(0)?,
            count: r.get(1)?,
            updated_at_ms: r.get(2)?,
        })
    })?
    .collect::<Result<_, _>>()?)
}

pub(crate) fn bot_lists(c: &Connection, bot: Uuid) -> Result<Vec<List>, Error> {
    lists(c, bot)
}

fn paged(
    c: &Connection,
    bot: Uuid,
    list: &str,
    prefix: &str,
    after: Option<&str>,
) -> Result<Page, Error> {
    let list = name(list)?;
    if prefix.chars().count() > ITEM_MAX || prefix.chars().any(char::is_control) {
        return Err(Error::InvalidRequest);
    }
    let mut page: Vec<String> = c
        .prepare(
            "SELECT item FROM seen_items WHERE bot=?1 AND list=?2 AND substr(item,1,length(?3))=?3
             AND (?4 IS NULL OR item>?4) ORDER BY item LIMIT ?5",
        )?
        .query_map(
            params![bot.to_string(), list, prefix, after, PAGE as i64 + 1],
            |r| r.get(0),
        )?
        .collect::<Result<_, _>>()?;
    let more = page.len() > PAGE;
    page.truncate(PAGE);
    let next = more.then(|| page.last().cloned()).flatten();
    Ok(Page {
        list: list.to_owned(),
        items: page,
        next,
    })
}

/// Every item of a list, oldest first.
fn all(c: &Connection, bot: Uuid, list: &str) -> Result<Vec<String>, Error> {
    Ok(c.prepare(
        "SELECT item FROM seen_items WHERE bot=?1 AND list=?2 ORDER BY added_at_ms, item",
    )?
    .query_map(params![bot.to_string(), list], |r| r.get(0))?
    .collect::<Result<_, _>>()?)
}

/// The Bot's own call, from a running turn of its own.
pub(crate) fn execute(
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
    let bot = identity.bot;
    if call.tool() == "list_seen" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Arguments {
            #[serde(default)]
            bot_id: Option<Uuid>,
            list: Option<String>,
            #[serde(default)]
            prefix: String,
            after: Option<String>,
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        let bot = crate::own_tools::named(&db.connection, identity, args.bot_id, profile)?;
        let Some(list) = args.list else {
            let lists = lists(&db.connection, bot)?;
            return Ok(
                json!({"lists":lists.iter().map(|l| json!({"list":l.name,"count":l.count})).collect::<Vec<_>>()}),
            );
        };
        let page = paged(
            &db.connection,
            bot,
            &list,
            &args.prefix,
            args.after.as_deref(),
        )?;
        return Ok(json!({"list": page.list, "items": page.items, "next": page.next}));
    }
    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments {
        id: Uuid,
        list: String,
        items: Vec<String>,
    }
    let args: Arguments =
        serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
    if args.id.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let list = name(&args.list)?.to_owned();
    let items = items(&args.items, ITEMS_PER_CALL)?;
    let subject = format!("bot:{}:{}", identity.bot, identity.thread);
    let digest = messages::receipts::digest(call.tool(), call.arguments())?;
    let tx = db.connection.transaction()?;
    // Told again after an uncertain answer, the first answer stands: the
    // items it called new were new, though they are now in the list.
    if let Some(answer) = messages::receipts::find::<Value>(&tx, &subject, args.id, &digest)? {
        return Ok(answer);
    }
    let answer = match call.tool() {
        "mark_seen" => {
            let new = mark(&tx, bot, &list, &items, now)?;
            json!({"list":list,"already_seen":items.len() - new.len(),"new":new})
        }
        "forget_seen" => json!({"list":list,"removed":forget(&tx, bot, &list, &items)?}),
        _ => return Err(Error::NotAllowed),
    };
    messages::receipts::save(&tx, &subject, args.id, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}

fn owner(c: &Connection, who: &Person, bot: Uuid) -> Result<(), Error> {
    let yes: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND owner=?2)",
        params![bot.to_string(), who.owner],
        |r| r.get(0),
    )?;
    if yes { Ok(()) } else { Err(Error::NotAllowed) }
}

impl Database {
    /// The Bot's seen lists, by name, with how many items each holds.
    pub fn seen_lists(&self, who: &Person, bot: Uuid) -> Result<Vec<List>, Error> {
        owner(&self.connection, who, bot)?;
        lists(&self.connection, bot)
    }

    /// Every item of one of the Bot's lists, oldest first.
    pub fn seen_items(&self, who: &Person, bot: Uuid, list: &str) -> Result<Items, Error> {
        owner(&self.connection, who, bot)?;
        let list = name(list)?;
        Ok(Items {
            list: list.to_owned(),
            items: all(&self.connection, bot, list)?,
        })
    }

    /// Bounded lexicographic page of one seen list with optional literal prefix
    /// and `after` cursor — the same contract Bots use in `list_seen`.
    pub fn seen_page(
        &self,
        who: &Person,
        bot: Uuid,
        list: &str,
        prefix: &str,
        after: Option<&str>,
    ) -> Result<Page, Error> {
        owner(&self.connection, who, bot)?;
        paged(&self.connection, bot, list, prefix, after)
    }

    /// **The person's edit of a list**: what they removed goes, what they
    /// added is recorded as seen. Items the Bot added meanwhile stay, since
    /// the edit names only what changed. Removing every item removes the
    /// list.
    pub fn edit_seen(
        &mut self,
        who: &Person,
        command: Uuid,
        bot: Uuid,
        list: &str,
        add: &[String],
        remove: &[String],
        now: i64,
    ) -> Result<messages::Receipt<Edited>, Error> {
        if command.is_nil() {
            return Err(Error::InvalidRequest);
        }
        let list = name(list)?.to_owned();
        let add = items(add, LIST_CAP)?;
        let remove = items(remove, LIST_CAP)?;
        let digest = messages::receipts::digest("edit-seen", &(bot, &list, &add, &remove))?;
        let subject = who.receipt_subject();
        let tx = self.connection.transaction()?;
        owner(&tx, who, bot)?;
        if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
            return Ok(messages::Receipt {
                answer,
                replayed: true,
            });
        }
        let removed = forget(&tx, bot, &list, &remove)?;
        let added = if add.is_empty() {
            0
        } else {
            mark(&tx, bot, &list, &add, now)?.len() as u64
        };
        let answer = Edited { added, removed };
        messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
        tx.commit()?;
        Ok(messages::Receipt {
            answer,
            replayed: false,
        })
    }
}
