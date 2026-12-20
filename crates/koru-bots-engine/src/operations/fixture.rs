// SPDX-License-Identifier: MPL-2.0
//! In-memory engine and a real directed conversation for the gateway's
//! protocol tests. No caller can supply an existing engine or a path.
use super::*;
use crate::{
    Database,
    authority::{Mint, Secret, Worker},
    membership::ProfileWorkspaces,
    messages::{self, Person},
    reach::{Access, Reach, Task},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy};
use rusqlite::params;

pub struct Session {
    pub db: Database,
    pub worker: Worker,
    pub thread: Uuid,
    pub person: Person,
    profile: ProfileWorkspaces,
}

impl Session {
    pub fn new(
        owner: String,
        home: WorkspaceId,
        profile: ProfileWorkspaces,
        access: BotAccess,
    ) -> Self {
        let mut db = Database::in_memory().unwrap();
        let bot = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let worker = Worker {
            bot,
            incarnation: Uuid::new_v4(),
        };
        let person = Person {
            owner,
            sender: "person".into(),
        };
        let grant = CapturedBotPolicy {
            workspace: home,
            destination: home,
            access,
            selected_pages: Default::default(),
            connections: Default::default(),
        };
        db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES (?1,?2,'Maker',x'7b7d',?3,x'5b5d','private')",params![bot.to_string(),person.owner,encode(&grant).unwrap()]).unwrap();
        Self::switch(
            &mut db,
            bot,
            &person,
            &profile,
            koru_ai_core::bots::BotScope::Profile,
        );
        db.connection.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'main','','active')",params![thread.to_string(),bot.to_string()]).unwrap();
        db.connection.execute("INSERT INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot')",params![thread.to_string(),bot.to_string()]).unwrap();
        db.connection.execute("INSERT INTO workers(bot,incarnation,started_at_ms,last_heard_at_ms) VALUES (?1,?2,0,0)",params![bot.to_string(),worker.incarnation.to_string()]).unwrap();
        db.accept_at(
            &person,
            &messages::Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: bot,
                thread: Some(thread),
                in_reply_to: None,
                body: "Update the page.".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
            None,
            1,
            Some(profile.workspace),
            Some(&profile),
        )
        .unwrap();
        Self {
            db,
            worker,
            thread,
            person,
            profile,
        }
    }
    pub fn launch(&mut self) -> (Secret, messages::Turn) {
        let predecessor = self.db.session_head(self.worker, self.thread).unwrap();
        let issued = self
            .db
            .mint_session(
                self.worker,
                Mint {
                    command: Uuid::new_v4(),
                    thread: self.thread,
                    predecessor,
                },
                2,
            )
            .unwrap();
        let access = Access {
            proof: Some(&self.profile),
            expected: Some(Task {
                workspace: self.profile.workspace,
                reach: Reach::Profile,
            }),
        };
        let delivery = self
            .db
            .claim_launched_session(
                self.worker,
                issued.session,
                messages::Resume::Rebuilt,
                65536,
                3,
                None,
                access,
            )
            .unwrap()
            .unwrap();
        self.db
            .delivery_accepted(delivery.turn, delivery.id)
            .unwrap();
        (issued.secret.unwrap(), delivery.turn)
    }
    pub fn operation(&self, operation: Uuid) -> Option<Record> {
        let key = Key {
            scope: self.person.owner.clone(),
            bot: self.worker.bot,
            thread: self.thread,
            operation,
        };
        ledger::load(&self.db.connection, &key).unwrap()
    }
    pub fn waiting(&self) -> bool {
        self.db
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE state='needs_you')",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
    pub fn artifacts(&self) -> usize {
        self.db
            .connection
            .query_row(
                "SELECT COUNT(*) FROM thread_artifacts WHERE thread=?1",
                [self.thread.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    }
    pub fn published(&self, message: Uuid) -> usize {
        self.db
            .connection
            .query_row(
                "SELECT COUNT(*) FROM outputs WHERE message=?1",
                [message.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    }
    pub fn notes(&self) -> Vec<Value> {
        self.db
            .read_messages(&self.person, self.thread, 0)
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == "setup_note")
            .flat_map(|m| m.content.references)
            .collect()
    }
    /// Exercise both executors under exactly the same authenticated turn.
    pub fn memory(
        &mut self,
        secret: &Secret,
        binding: Uuid,
        call: &crate::authority::Call,
        profile: Option<&ProfileWorkspaces>,
    ) -> Result<crate::worker::Reply, Error> {
        crate::own_tools::memory(
            &mut self.db,
            secret,
            binding,
            call.descriptor(),
            Some(crate::worker::MemoryRead {
                arguments: call.arguments().clone(),
                profile: profile.cloned(),
            }),
        )
    }

    pub fn own(
        &mut self,
        secret: &Secret,
        binding: Uuid,
        call: &crate::authority::Call,
    ) -> Result<Value, Error> {
        crate::own_tools::execute_scoped(
            &mut self.db,
            secret,
            binding,
            call,
            5,
            Some(&self.profile),
        )
    }
    pub fn set_test_reach(&mut self, reach: Option<Reach>) {
        if reach.is_none() {
            self.make_local();
        }
        let mut details: Value = decode(
            &self
                .db
                .connection
                .query_row("SELECT details FROM turns WHERE state='running'", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .unwrap(),
        )
        .unwrap();
        match reach {
            Some(value) => details["reach"] = serde_json::json!(value),
            None => {
                details.as_object_mut().unwrap().remove("reach");
                details.as_object_mut().unwrap().remove("workspace");
            }
        }
        self.db
            .connection
            .execute(
                "UPDATE turns SET details=?1 WHERE state='running'",
                [encode(&details).unwrap()],
            )
            .unwrap();
    }
    pub fn restrict_page_edits(&mut self) {
        self.db.connection.execute("UPDATE bots SET access=CAST(json_set(CAST(access AS TEXT),'$.access','default') AS BLOB)",[]).unwrap();
    }
    // Exercise the same authorized switch for original deliveries, recovery
    // and revocation at every simulated gateway boundary.
    fn switch(
        db: &mut Database,
        bot: Uuid,
        person: &Person,
        profile: &ProfileWorkspaces,
        scope: koru_ai_core::bots::BotScope,
    ) {
        use crate::person::{Change, Command, Request};
        let (home,revision):(String,u64)=db.connection.query_row(
            "SELECT json_extract(CAST(access AS TEXT),'$.workspace'), revision FROM bots WHERE id=?1",
            [bot.to_string()],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        let workspace = Uuid::parse_str(&home).unwrap();
        let mut proof = profile.clone();
        proof.workspace = workspace;
        let request = Request {
            sender: format!("person:{}", person.owner),
            owner: person.owner.clone(),
            profile: Some(proof),
            command: Command::Change {
                id: Uuid::new_v4(),
                action: Change::SetScope {
                    bot,
                    workspace,
                    profile: profile.profile,
                    revision,
                    scope,
                },
            },
        };
        crate::person::handle(
            db,
            &crate::observations::LiveEvents::default(),
            &mut crate::questions::Transient::default(),
            request,
            1,
        )
        .unwrap();
    }
    pub fn make_local(&mut self) {
        Self::switch(
            &mut self.db,
            self.worker.bot,
            &self.person,
            &self.profile,
            koru_ai_core::bots::BotScope::Workspace,
        );
    }
}
