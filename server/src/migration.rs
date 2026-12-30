use sea_orm_migration::{async_trait::async_trait, prelude::*};

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(M0001Init),
            Box::new(M0002OAuth),
            Box::new(M0003Features),
            Box::new(M0004Jmap),
            Box::new(M0005AccountPosition),
            Box::new(M0006MessageIndex),
            Box::new(M0007IdentityCanSend),
            Box::new(M0008Security),
            Box::new(M0009AdminOps),
            Box::new(M0010AuditLogs),
            Box::new(M0011Roles),
            Box::new(M0012CustomRoles),
            Box::new(M0013Suite),
            Box::new(M0014FtsDav),
            Box::new(M0015TasksMemos),
            Box::new(M0016EwsMailIds),
            Box::new(M0017WebmailUrl),
            Box::new(M0018Followups),
            Box::new(M0019SmimeCerts),
            Box::new(M0020Notes),
            Box::new(M0021Assistant),
            Box::new(M0022DeviceCache),
            Box::new(M0023SmartInbox),
        ]
    }
}

/// Inbox tabs, and what the user decided about senders.
struct M0023SmartInbox;

impl MigrationName for M0023SmartInbox {
    fn name(&self) -> &str {
        "m0023_smart_inbox"
    }
}

#[async_trait]
impl MigrationTrait for M0023SmartInbox {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for n in ["category", "unsubscribe"] {
            m.alter_table(Table::alter().table(Alias::new("message_index")).add_column(ColumnDef::new(Alias::new(n)).string()).to_owned())
                .await?;
        }
        m.create_index(
            Index::create()
                .name("idx_message_index_category")
                .table(Alias::new("message_index"))
                .col(Alias::new("account_id"))
                .col(Alias::new("folder"))
                .col(Alias::new("category"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table(Alias::new("mail_senders"))
                .col(&mut id_col())
                .col(c("user_id").integer().not_null())
                .col(c("address").string().not_null())
                .col(c("category").string())
                .col(c("unsubscribed_at").big_integer())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("mail_senders"), Alias::new("user_id"))
                        .to(Alias::new("users"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_mail_senders_user_address")
                .table(Alias::new("mail_senders"))
                .col(Alias::new("user_id"))
                .col(Alias::new("address"))
                .unique()
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("mail_senders")).to_owned()).await?;
        m.drop_index(Index::drop().name("idx_message_index_category").table(Alias::new("message_index")).to_owned()).await?;
        for n in ["category", "unsubscribe"] {
            m.alter_table(Table::alter().table(Alias::new("message_index")).drop_column(Alias::new(n)).to_owned()).await?;
        }
        Ok(())
    }
}

/// What the page of the desktop app keeps for reading offline while there is a PIN.
struct M0022DeviceCache;

impl MigrationName for M0022DeviceCache {
    fn name(&self) -> &str {
        "m0022_device_cache"
    }
}

#[async_trait]
impl MigrationTrait for M0022DeviceCache {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        let c = |n: &str| ColumnDef::new(Alias::new(n));
        m.create_table(
            Table::create()
                .table(Alias::new("device_cache"))
                .col(c("place").string().not_null())
                .col(c("store").string().not_null())
                .col(c("key").string().not_null())
                .col(c("value").text().not_null())
                .primary_key(Index::create().col(Alias::new("place")).col(Alias::new("store")).col(Alias::new("key")))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("device_cache")).to_owned()).await
    }
}

/// The assistant: its chats, saved summaries, and vectors for search by meaning.
struct M0021Assistant;

impl MigrationName for M0021Assistant {
    fn name(&self) -> &str {
        "m0021_assistant"
    }
}

#[async_trait]
impl MigrationTrait for M0021Assistant {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        table(
            m,
            "ai_chats",
            vec![
                c("title").text().not_null().to_owned(),
                c("data").text().not_null().to_owned(),
                c("updated_at").big_integer().not_null().to_owned(),
            ],
        )
        .await?;
        table(
            m,
            "ai_summaries",
            vec![
                c("hash").string().not_null().to_owned(),
                c("text").text().not_null().to_owned(),
                c("created_at").big_integer().not_null().to_owned(),
            ],
        )
        .await?;
        m.create_table(
            Table::create()
                .table(Alias::new("ai_vectors"))
                .col(c("index_id").integer().not_null().primary_key())
                .col(c("account_id").integer().not_null())
                .col(c("model").string().not_null())
                .col(c("data").blob().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("ai_vectors"), Alias::new("index_id"))
                        .to(Alias::new("message_index"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_ai_vectors_account")
                .table(Alias::new("ai_vectors"))
                .col(Alias::new("account_id"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["ai_vectors", "ai_summaries", "ai_chats"] {
            m.drop_table(Table::drop().table(Alias::new(t)).to_owned()).await?;
        }
        Ok(())
    }
}

/// PeltyNotes: notes, their older versions, and the files in them.
struct M0020Notes;

impl MigrationName for M0020Notes {
    fn name(&self) -> &str {
        "m0020_notes"
    }
}

#[async_trait]
impl MigrationTrait for M0020Notes {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        let user = |t: &str| {
            ForeignKey::create()
                .from(Alias::new(t), Alias::new("user_id"))
                .to(Alias::new("users"), Alias::new("id"))
                .on_delete(ForeignKeyAction::Cascade)
                .to_owned()
        };
        m.create_table(
            Table::create()
                .table(Alias::new("notes"))
                .col(&mut id_col())
                .col(c("user_id").integer().not_null())
                .col(c("key").string().not_null())
                .col(c("title").text().not_null())
                .col(c("folder").text().not_null())
                .col(c("body").text().not_null())
                .col(c("pinned").boolean().not_null())
                .col(c("state").integer().not_null())
                .col(c("rev").integer().not_null())
                .col(c("seq").big_integer().not_null())
                .col(c("public_token").string().null().unique_key())
                .col(c("public_theme").string().not_null().default(""))
                .col(c("created_at").big_integer().not_null())
                .col(c("updated_at").big_integer().not_null())
                .index(Index::create().col(Alias::new("user_id")).col(Alias::new("key")).unique())
                .foreign_key(&mut user("notes"))
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_notes_seq")
                .table(Alias::new("notes"))
                .col(Alias::new("user_id"))
                .col(Alias::new("seq"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table(Alias::new("note_versions"))
                .col(&mut id_col())
                .col(c("note_id").integer().not_null())
                .col(c("title").text().not_null())
                .col(c("body").text().not_null())
                .col(c("created_at").big_integer().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("note_versions"), Alias::new("note_id"))
                        .to(Alias::new("notes"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_note_versions_note")
                .table(Alias::new("note_versions"))
                .col(Alias::new("note_id"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table(Alias::new("note_files"))
                .col(&mut id_col())
                .col(c("user_id").integer().not_null())
                .col(c("key").string().not_null())
                .col(c("name").text().not_null())
                .col(c("mime").string().not_null())
                .col(c("size").big_integer().not_null())
                .col(c("data").blob().not_null())
                .col(c("created_at").big_integer().not_null())
                .index(Index::create().col(Alias::new("user_id")).col(Alias::new("key")).unique())
                .foreign_key(&mut user("note_files"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["note_files", "note_versions", "notes"] {
            m.drop_table(Table::drop().table(Alias::new(t)).to_owned()).await?;
        }
        Ok(())
    }
}

/// S/MIME certificates: own ones with a private key, and those of other people.
struct M0019SmimeCerts;

impl MigrationName for M0019SmimeCerts {
    fn name(&self) -> &str {
        "m0019_smime_certs"
    }
}

#[async_trait]
impl MigrationTrait for M0019SmimeCerts {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("smime_certs"))
                .col(&mut id_col())
                .col(c("user_id").integer().not_null())
                .col(c("fingerprint").string().not_null())
                .col(c("certs").text().not_null())
                .col(c("private_key").text().null())
                .col(c("created_at").timestamp_with_time_zone().not_null())
                .index(
                    Index::create()
                        .col(Alias::new("user_id"))
                        .col(Alias::new("fingerprint"))
                        .unique(),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("smime_certs"), Alias::new("user_id"))
                        .to(Alias::new("users"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("smime_certs")).to_owned()).await
    }
}

/// Sent messages that should get an answer.
struct M0018Followups;

impl MigrationName for M0018Followups {
    fn name(&self) -> &str {
        "m0018_followups"
    }
}

#[async_trait]
impl MigrationTrait for M0018Followups {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("followups"))
                .col(&mut id_col())
                .col(c("user_id").integer().not_null())
                .col(c("account_id").integer().not_null())
                .col(c("message_id").text().not_null())
                .col(c("thread_root").text().not_null())
                .col(c("subject").text().not_null())
                .col(c("recipients").text().not_null())
                .col(c("sent_at").big_integer().not_null())
                .col(c("due_at").big_integer().not_null())
                .col(c("reminded").boolean().not_null().default(false))
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("followups"), Alias::new("user_id"))
                        .to(Alias::new("users"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("followups"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("followups")).to_owned()).await
    }
}

struct M0017WebmailUrl;

impl MigrationName for M0017WebmailUrl {
    fn name(&self) -> &str {
        "m0017_webmail_url"
    }
}

#[async_trait]
impl MigrationTrait for M0017WebmailUrl {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("accounts"))
                .add_column(c("webmail_url").text().null())
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("accounts"))
                .drop_column(Alias::new("webmail_url"))
                .to_owned(),
        )
        .await
    }
}

struct M0016EwsMailIds;

impl MigrationName for M0016EwsMailIds {
    fn name(&self) -> &str {
        "m0016_ews_mail_ids"
    }
}

#[async_trait]
impl MigrationTrait for M0016EwsMailIds {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("ews_mail_ids"))
                .col(&mut id_col())
                .col(c("account_id").integer().not_null())
                .col(c("item_id").text().not_null())
                .index(
                    Index::create()
                        .col(Alias::new("account_id"))
                        .col(Alias::new("item_id"))
                        .unique(),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("ews_mail_ids"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("ews_mail_ids")).to_owned())
            .await
    }
}

/// Tasks (VTODO) and memos (VJOURNAL / sticky notes): lists with the same sync sources as
/// calendars, plus their items.
struct M0015TasksMemos;

impl MigrationName for M0015TasksMemos {
    fn name(&self) -> &str {
        "m0015_tasks_memos"
    }
}

#[async_trait]
impl MigrationTrait for M0015TasksMemos {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        table(
            m,
            "task_lists",
            vec![
                c("kind").string().not_null().default("tasks").to_owned(),
                c("name").string().not_null().to_owned(),
                c("color").string().not_null().default("#0a84ff").to_owned(),
                c("source").string().not_null().default("local").to_owned(),
                c("external_url").text().null().to_owned(),
                c("external_id").text().null().to_owned(),
                c("sync_token").text().null().to_owned(),
                c("account_id").integer().null().to_owned(),
                c("auth_user").string().null().to_owned(),
                c("auth_pass").text().null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        for (name, cols) in [
            (
                "tasks",
                vec![
                    c("title").string().not_null().to_owned(),
                    c("notes").text().null().to_owned(),
                    c("due_at").big_integer().null().to_owned(),
                    c("completed")
                        .boolean()
                        .not_null()
                        .default(false)
                        .to_owned(),
                    c("completed_at").big_integer().null().to_owned(),
                    c("priority").integer().not_null().default(0).to_owned(),
                ],
            ),
            (
                "memos",
                vec![
                    c("title").string().not_null().to_owned(),
                    c("body").text().null().to_owned(),
                ],
            ),
        ] {
            let mut t = Table::create();
            t.table(Alias::new(name))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("list_id").integer().not_null().to_owned())
                .col(&mut c("uid").string().not_null().to_owned());
            for mut col in cols {
                t.col(&mut col);
            }
            t.col(&mut c("raw_ics").text().null().to_owned())
                // CalDAV object URL or provider id once the item exists remotely.
                .col(&mut c("remote_href").text().null().to_owned())
                .col(&mut c("created_at").big_integer().not_null().to_owned())
                .col(&mut c("updated_at").big_integer().not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new(name), Alias::new("list_id"))
                        .to(Alias::new("task_lists"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                );
            m.create_table(t.to_owned()).await?;
            m.create_index(
                Index::create()
                    .if_not_exists()
                    .name(format!("idx_{name}_list_uid"))
                    .table(Alias::new(name))
                    .col(Alias::new("list_id"))
                    .col(Alias::new("uid"))
                    .unique()
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["memos", "tasks", "task_lists"] {
            m.drop_table(Table::drop().table(Alias::new(t)).if_exists().to_owned())
                .await?;
        }
        Ok(())
    }
}

struct M0014FtsDav;

impl MigrationName for M0014FtsDav {
    fn name(&self) -> &str {
        "m0014_fts_dav"
    }
}

#[async_trait]
impl MigrationTrait for M0014FtsDav {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for mut col in [
            c("msg_date").big_integer().null().to_owned(),
            c("has_attachment")
                .boolean()
                .not_null()
                .default(false)
                .to_owned(),
            c("from_addr").string().null().to_owned(),
            c("to_addrs").text().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("message_index"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_message_index_msg_date")
                .table(Alias::new("message_index"))
                .col(Alias::new("account_id"))
                .col(Alias::new("msg_date"))
                .to_owned(),
        )
        .await?;

        for mut col in [
            c("auth_user").string().null().to_owned(),
            c("auth_pass").text().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("calendars"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }
        for mut col in [
            c("auth_user").string().null().to_owned(),
            c("auth_pass").text().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("contact_sources"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }

        // SQLite FTS5; Postgres uses message_index columns + ILIKE / plain SQL filters.
        let backend = m.get_database_backend();
        if matches!(backend, sea_orm::DatabaseBackend::Sqlite) {
            m.get_connection()
                .execute_unprepared(
                    "CREATE VIRTUAL TABLE IF NOT EXISTS message_fts USING fts5(
                        search_text,
                        account_id UNINDEXED,
                        folder UNINDEXED,
                        uid UNINDEXED,
                        seen UNINDEXED,
                        has_attachment UNINDEXED,
                        msg_date UNINDEXED,
                        from_addr UNINDEXED,
                        to_addrs UNINDEXED
                    )",
                )
                .await?;
            m.get_connection()
                .execute_unprepared(
                    "INSERT INTO message_fts(
                        rowid, search_text, account_id, folder, uid, seen, has_attachment, msg_date, from_addr, to_addrs
                     )
                     SELECT id, coalesce(search_text, ''), account_id, folder, uid, CASE WHEN seen THEN 1 ELSE 0 END,
                            0, NULL, '', ''
                     FROM message_index
                     WHERE NOT EXISTS (SELECT 1 FROM message_fts WHERE rowid = message_index.id)",
                )
                .await
                .ok();
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        if matches!(m.get_database_backend(), sea_orm::DatabaseBackend::Sqlite) {
            m.get_connection()
                .execute_unprepared("DROP TABLE IF EXISTS message_fts")
                .await?;
        }
        Ok(())
    }
}

struct M0013Suite;

impl MigrationName for M0013Suite {
    fn name(&self) -> &str {
        "m0013_suite"
    }
}

#[async_trait]
impl MigrationTrait for M0013Suite {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        table(
            m,
            "calendars",
            vec![
                c("name").string().not_null().to_owned(),
                c("color").string().not_null().default("#0a84ff").to_owned(),
                c("source").string().not_null().default("local").to_owned(),
                c("external_url").text().null().to_owned(),
                c("external_id").string().null().to_owned(),
                c("sync_token").text().null().to_owned(),
                c("account_id").integer().null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("events"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("calendar_id").integer().not_null().to_owned())
                .col(&mut c("uid").string().not_null().to_owned())
                .col(&mut c("summary").string().not_null().to_owned())
                .col(&mut c("description").text().null().to_owned())
                .col(&mut c("location").string().null().to_owned())
                .col(&mut c("start_at").big_integer().not_null().to_owned())
                .col(&mut c("end_at").big_integer().not_null().to_owned())
                .col(&mut c("all_day").boolean().not_null().default(false).to_owned())
                .col(&mut c("tzid").string().null().to_owned())
                .col(&mut c("rrule").text().null().to_owned())
                .col(&mut c("attendees").text().not_null().to_owned())
                .col(&mut c("raw_ics").text().null().to_owned())
                .col(&mut c("updated_at").big_integer().not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("events"), Alias::new("calendar_id"))
                        .to(Alias::new("calendars"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_events_cal_uid")
                .table(Alias::new("events"))
                .col(Alias::new("calendar_id"))
                .col(Alias::new("uid"))
                .unique()
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_events_range")
                .table(Alias::new("events"))
                .col(Alias::new("calendar_id"))
                .col(Alias::new("start_at"))
                .to_owned(),
        )
        .await?;

        table(
            m,
            "contact_sources",
            vec![
                c("kind").string().not_null().to_owned(),
                c("url").text().null().to_owned(),
                c("account_id").integer().null().to_owned(),
                c("sync_token").text().null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        for mut col in [
            c("phone").string().null().to_owned(),
            c("org").string().null().to_owned(),
            c("notes").text().null().to_owned(),
            c("avatar_url").string().null().to_owned(),
            c("source").string().not_null().default("local").to_owned(),
            c("external_id").string().null().to_owned(),
            c("source_id").integer().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("contacts"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }

        table(
            m,
            "labels",
            vec![
                c("account_id").integer().null().to_owned(),
                c("name").string().not_null().to_owned(),
                c("color").string().not_null().default("#8e8e93").to_owned(),
                c("keyword").string().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("message_labels"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("folder").string().not_null().to_owned())
                .col(&mut c("uid").big_integer().not_null().to_owned())
                .col(&mut c("label_id").integer().not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("message_labels"), Alias::new("label_id"))
                        .to(Alias::new("labels"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_message_labels_unique")
                .table(Alias::new("message_labels"))
                .col(Alias::new("account_id"))
                .col(Alias::new("folder"))
                .col(Alias::new("uid"))
                .col(Alias::new("label_id"))
                .unique()
                .to_owned(),
        )
        .await?;

        table(
            m,
            "pgp_pubkeys",
            vec![
                c("email").string().not_null().to_owned(),
                c("fingerprint").string().not_null().to_owned(),
                c("armored").text().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("shared_mailboxes"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("user_id").integer().not_null().to_owned())
                .col(&mut c("can_write").boolean().not_null().default(true).to_owned())
                .col(&mut c("can_send").boolean().not_null().default(true).to_owned())
                .col(
                    &mut c("created_at")
                        .timestamp_with_time_zone()
                        .not_null()
                        .to_owned(),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("shared_mailboxes"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("shared_mailboxes"), Alias::new("user_id"))
                        .to(Users::Table, Users::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_shared_mailboxes_unique")
                .table(Alias::new("shared_mailboxes"))
                .col(Alias::new("account_id"))
                .col(Alias::new("user_id"))
                .unique()
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("message_assignments"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("folder").string().not_null().to_owned())
                .col(&mut c("uid").big_integer().not_null().to_owned())
                .col(&mut c("assignee_id").integer().not_null().to_owned())
                .col(&mut c("status").string().not_null().default("open").to_owned())
                .col(&mut c("updated_at").big_integer().not_null().to_owned())
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_message_assignments_unique")
                .table(Alias::new("message_assignments"))
                .col(Alias::new("account_id"))
                .col(Alias::new("folder"))
                .col(Alias::new("uid"))
                .unique()
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("message_notes"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("folder").string().not_null().to_owned())
                .col(&mut c("uid").big_integer().not_null().to_owned())
                .col(&mut c("author_id").integer().not_null().to_owned())
                .col(&mut c("body").text().not_null().to_owned())
                .col(
                    &mut c("created_at")
                        .timestamp_with_time_zone()
                        .not_null()
                        .to_owned(),
                )
                .to_owned(),
        )
        .await?;

        table(
            m,
            "saved_searches",
            vec![
                c("name").string().not_null().to_owned(),
                c("query").text().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("vacation_settings"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().unique_key().to_owned())
                .col(&mut c("enabled").boolean().not_null().default(false).to_owned())
                .col(&mut c("subject").string().not_null().default("").to_owned())
                .col(&mut c("body").text().not_null().to_owned())
                .col(&mut c("start_at").big_integer().null().to_owned())
                .col(&mut c("end_at").big_integer().null().to_owned())
                .col(
                    &mut c("reply_interval_hours")
                        .integer()
                        .not_null()
                        .default(24)
                        .to_owned(),
                )
                .col(&mut c("updated_at").big_integer().not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("vacation_settings"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Alias::new("vacation_replies"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("sender_email").string().not_null().to_owned())
                .col(&mut c("last_at").big_integer().not_null().to_owned())
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_vacation_replies_unique")
                .table(Alias::new("vacation_replies"))
                .col(Alias::new("account_id"))
                .col(Alias::new("sender_email"))
                .unique()
                .to_owned(),
        )
        .await?;

        m.alter_table(
            Table::alter()
                .table(Alias::new("message_index"))
                .add_column(&mut c("search_text").text().null().to_owned())
                .to_owned(),
        )
        .await?;

        for (k, v) in [
            ("feature_calendar", "true"),
            ("feature_ai", "false"),
            ("feature_pgp", "true"),
            ("feature_shared_mail", "false"),
        ] {
            m.get_connection()
                .execute_unprepared(&format!(
                    "INSERT INTO settings (key, value) SELECT '{k}', '{v}' WHERE NOT EXISTS (SELECT 1 FROM settings WHERE key = '{k}')"
                ))
                .await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in [
            "vacation_replies",
            "vacation_settings",
            "saved_searches",
            "message_notes",
            "message_assignments",
            "shared_mailboxes",
            "pgp_pubkeys",
            "message_labels",
            "labels",
            "contact_sources",
            "events",
            "calendars",
        ] {
            m.drop_table(Table::drop().table(Alias::new(t)).if_exists().to_owned())
                .await?;
        }
        m.alter_table(
            Table::alter()
                .table(Alias::new("message_index"))
                .drop_column(Alias::new("search_text"))
                .to_owned(),
        )
        .await?;
        for col in [
            "phone",
            "org",
            "notes",
            "avatar_url",
            "source",
            "external_id",
            "source_id",
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("contacts"))
                    .drop_column(Alias::new(col))
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }
}

struct M0010AuditLogs;
struct M0012CustomRoles;
impl MigrationName for M0012CustomRoles {
    fn name(&self) -> &str {
        "m0012_custom_roles"
    }
}
#[async_trait]
impl MigrationTrait for M0012CustomRoles {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("custom_roles"))
                .col(&mut c("id").string().not_null().primary_key().to_owned())
                .col(&mut c("name").string().not_null().unique_key().to_owned())
                .col(&mut c("description").string().not_null().to_owned())
                .col(&mut c("permissions").text().not_null().to_owned())
                .to_owned(),
        )
        .await
    }
    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("custom_roles")).to_owned())
            .await
    }
}
struct M0011Roles;
impl MigrationName for M0011Roles {
    fn name(&self) -> &str {
        "m0011_roles"
    }
}
#[async_trait]
impl MigrationTrait for M0011Roles {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("users"))
                .add_column(
                    &mut c("admin_role")
                        .string()
                        .not_null()
                        .default("member")
                        .to_owned(),
                )
                .to_owned(),
        )
        .await
    }
    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("users"))
                .drop_column(Alias::new("admin_role"))
                .to_owned(),
        )
        .await
    }
}
impl MigrationName for M0010AuditLogs {
    fn name(&self) -> &str {
        "m0010_audit_logs"
    }
}
#[async_trait]
impl MigrationTrait for M0010AuditLogs {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("audit_logs"))
                .col(&mut id_col())
                .col(&mut c("actor_id").integer().not_null().to_owned())
                .col(&mut c("actor_email").string().not_null().to_owned())
                .col(&mut c("method").string().not_null().to_owned())
                .col(&mut c("path").string().not_null().to_owned())
                .col(&mut c("status").integer().null().to_owned())
                .col(
                    &mut c("created_at")
                        .timestamp_with_time_zone()
                        .not_null()
                        .to_owned(),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_audit_created")
                .table(Alias::new("audit_logs"))
                .col(Alias::new("created_at"))
                .col(Alias::new("id"))
                .to_owned(),
        )
        .await
    }
    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("audit_logs")).to_owned())
            .await
    }
}

struct M0001Init;

impl MigrationName for M0001Init {
    fn name(&self) -> &str {
        "m0001_init"
    }
}

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
    Email,
    Name,
    PasswordHash,
    IsAdmin,
    WebauthnId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Sessions {
    Table,
    Id,
    UserId,
    TokenHash,
    UserAgent,
    CreatedAt,
    ExpiresAt,
}

#[derive(DeriveIden)]
enum Passkeys {
    Table,
    Id,
    UserId,
    Name,
    CredentialId,
    Data,
    CreatedAt,
    LastUsedAt,
}

#[derive(DeriveIden)]
enum Accounts {
    Table,
    Id,
    UserId,
    Name,
    Email,
    Color,
    ImapHost,
    ImapPort,
    ImapSecurity,
    ImapUsername,
    ImapPassword,
    SmtpHost,
    SmtpPort,
    SmtpSecurity,
    SmtpUsername,
    SmtpPassword,
    AcceptInvalidCerts,
    Notify,
    LastUid,
    UidValidity,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Identities {
    Table,
    Id,
    UserId,
    AccountId,
    Name,
    Email,
    ReplyTo,
    Signature,
    Color,
    IsDefault,
    CreatedAt,
}

#[derive(DeriveIden)]
enum PushSubscriptions {
    Table,
    Id,
    UserId,
    Endpoint,
    EndpointHash,
    P256dh,
    Auth,
    DeviceName,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Settings {
    Table,
    Key,
    Value,
}

fn pk(col: impl IntoIden) -> ColumnDef {
    ColumnDef::new(col)
        .integer()
        .not_null()
        .auto_increment()
        .primary_key()
        .to_owned()
}

fn ts(col: impl IntoIden) -> ColumnDef {
    ColumnDef::new(col)
        .timestamp_with_time_zone()
        .not_null()
        .to_owned()
}

fn user_fk<T: IntoIden + 'static>(table: T, col: T) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .from(table, col)
        .to(Users::Table, Users::Id)
        .on_delete(ForeignKeyAction::Cascade)
        .to_owned()
}

#[async_trait]
impl MigrationTrait for M0001Init {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Users::Table)
                .if_not_exists()
                .col(pk(Users::Id))
                .col(
                    ColumnDef::new(Users::Email)
                        .string()
                        .not_null()
                        .unique_key(),
                )
                .col(ColumnDef::new(Users::Name).string().not_null())
                .col(ColumnDef::new(Users::PasswordHash).string().null())
                .col(
                    ColumnDef::new(Users::IsAdmin)
                        .boolean()
                        .not_null()
                        .default(false),
                )
                .col(ColumnDef::new(Users::WebauthnId).string().not_null())
                .col(ts(Users::CreatedAt))
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Sessions::Table)
                .if_not_exists()
                .col(pk(Sessions::Id))
                .col(ColumnDef::new(Sessions::UserId).integer().not_null())
                .col(
                    ColumnDef::new(Sessions::TokenHash)
                        .string()
                        .not_null()
                        .unique_key(),
                )
                .col(ColumnDef::new(Sessions::UserAgent).string().null())
                .col(ts(Sessions::CreatedAt))
                .col(ts(Sessions::ExpiresAt))
                .foreign_key(&mut user_fk(Sessions::Table, Sessions::UserId))
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Passkeys::Table)
                .if_not_exists()
                .col(pk(Passkeys::Id))
                .col(ColumnDef::new(Passkeys::UserId).integer().not_null())
                .col(ColumnDef::new(Passkeys::Name).string().not_null())
                .col(
                    ColumnDef::new(Passkeys::CredentialId)
                        .string()
                        .not_null()
                        .unique_key(),
                )
                .col(ColumnDef::new(Passkeys::Data).text().not_null())
                .col(ts(Passkeys::CreatedAt))
                .col(
                    ColumnDef::new(Passkeys::LastUsedAt)
                        .timestamp_with_time_zone()
                        .null(),
                )
                .foreign_key(&mut user_fk(Passkeys::Table, Passkeys::UserId))
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Accounts::Table)
                .if_not_exists()
                .col(pk(Accounts::Id))
                .col(ColumnDef::new(Accounts::UserId).integer().not_null())
                .col(ColumnDef::new(Accounts::Name).string().not_null())
                .col(ColumnDef::new(Accounts::Email).string().not_null())
                .col(ColumnDef::new(Accounts::Color).string().not_null())
                .col(ColumnDef::new(Accounts::ImapHost).string().not_null())
                .col(ColumnDef::new(Accounts::ImapPort).integer().not_null())
                .col(ColumnDef::new(Accounts::ImapSecurity).string().not_null())
                .col(ColumnDef::new(Accounts::ImapUsername).string().not_null())
                .col(ColumnDef::new(Accounts::ImapPassword).text().not_null())
                .col(ColumnDef::new(Accounts::SmtpHost).string().not_null())
                .col(ColumnDef::new(Accounts::SmtpPort).integer().not_null())
                .col(ColumnDef::new(Accounts::SmtpSecurity).string().not_null())
                .col(ColumnDef::new(Accounts::SmtpUsername).string().not_null())
                .col(ColumnDef::new(Accounts::SmtpPassword).text().not_null())
                .col(
                    ColumnDef::new(Accounts::AcceptInvalidCerts)
                        .boolean()
                        .not_null()
                        .default(false),
                )
                .col(
                    ColumnDef::new(Accounts::Notify)
                        .boolean()
                        .not_null()
                        .default(true),
                )
                .col(
                    ColumnDef::new(Accounts::LastUid)
                        .big_integer()
                        .not_null()
                        .default(0),
                )
                .col(
                    ColumnDef::new(Accounts::UidValidity)
                        .big_integer()
                        .not_null()
                        .default(0),
                )
                .col(ts(Accounts::CreatedAt))
                .foreign_key(&mut user_fk(Accounts::Table, Accounts::UserId))
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Identities::Table)
                .if_not_exists()
                .col(pk(Identities::Id))
                .col(ColumnDef::new(Identities::UserId).integer().not_null())
                .col(ColumnDef::new(Identities::AccountId).integer().not_null())
                .col(ColumnDef::new(Identities::Name).string().not_null())
                .col(ColumnDef::new(Identities::Email).string().not_null())
                .col(ColumnDef::new(Identities::ReplyTo).string().null())
                .col(ColumnDef::new(Identities::Signature).text().null())
                .col(ColumnDef::new(Identities::Color).string().not_null())
                .col(
                    ColumnDef::new(Identities::IsDefault)
                        .boolean()
                        .not_null()
                        .default(false),
                )
                .col(ts(Identities::CreatedAt))
                .foreign_key(&mut user_fk(Identities::Table, Identities::UserId))
                .foreign_key(
                    ForeignKey::create()
                        .from(Identities::Table, Identities::AccountId)
                        .to(Accounts::Table, Accounts::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(PushSubscriptions::Table)
                .if_not_exists()
                .col(pk(PushSubscriptions::Id))
                .col(
                    ColumnDef::new(PushSubscriptions::UserId)
                        .integer()
                        .not_null(),
                )
                .col(
                    ColumnDef::new(PushSubscriptions::Endpoint)
                        .text()
                        .not_null(),
                )
                .col(
                    ColumnDef::new(PushSubscriptions::EndpointHash)
                        .string()
                        .not_null()
                        .unique_key(),
                )
                .col(
                    ColumnDef::new(PushSubscriptions::P256dh)
                        .string()
                        .not_null(),
                )
                .col(ColumnDef::new(PushSubscriptions::Auth).string().not_null())
                .col(
                    ColumnDef::new(PushSubscriptions::DeviceName)
                        .string()
                        .not_null(),
                )
                .col(ts(PushSubscriptions::CreatedAt))
                .foreign_key(&mut user_fk(
                    PushSubscriptions::Table,
                    PushSubscriptions::UserId,
                ))
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Settings::Table)
                .if_not_exists()
                .col(
                    ColumnDef::new(Settings::Key)
                        .string()
                        .not_null()
                        .primary_key(),
                )
                .col(ColumnDef::new(Settings::Value).text().not_null())
                .to_owned(),
        )
        .await?;

        for (name, table, col) in [
            (
                "idx_accounts_user",
                Accounts::Table.into_iden(),
                Accounts::UserId.into_iden(),
            ),
            (
                "idx_identities_user",
                Identities::Table.into_iden(),
                Identities::UserId.into_iden(),
            ),
            (
                "idx_push_user",
                PushSubscriptions::Table.into_iden(),
                PushSubscriptions::UserId.into_iden(),
            ),
            (
                "idx_passkeys_user",
                Passkeys::Table.into_iden(),
                Passkeys::UserId.into_iden(),
            ),
        ] {
            m.create_index(
                Index::create()
                    .if_not_exists()
                    .name(name)
                    .table(table)
                    .col(col)
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in [
            PushSubscriptions::Table.into_iden(),
            Identities::Table.into_iden(),
            Accounts::Table.into_iden(),
            Passkeys::Table.into_iden(),
            Sessions::Table.into_iden(),
            Users::Table.into_iden(),
            Settings::Table.into_iden(),
        ] {
            m.drop_table(Table::drop().table(t).if_exists().to_owned())
                .await?;
        }
        Ok(())
    }
}

struct M0002OAuth;

impl MigrationName for M0002OAuth {
    fn name(&self) -> &str {
        "m0002_oauth"
    }
}

#[derive(DeriveIden)]
enum AccountsOAuth {
    #[sea_orm(iden = "accounts")]
    Table,
    AuthType,
    OauthRefresh,
    OauthAccess,
    OauthExpires,
}

#[derive(DeriveIden)]
enum UserLogins {
    Table,
    Id,
    UserId,
    Provider,
    Subject,
    Email,
    CreatedAt,
}

#[async_trait]
impl MigrationTrait for M0002OAuth {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // SQLite only allows one column per ALTER TABLE
        for col in [
            ColumnDef::new(AccountsOAuth::AuthType)
                .string()
                .not_null()
                .default("password")
                .to_owned(),
            ColumnDef::new(AccountsOAuth::OauthRefresh)
                .text()
                .null()
                .to_owned(),
            ColumnDef::new(AccountsOAuth::OauthAccess)
                .text()
                .null()
                .to_owned(),
            ColumnDef::new(AccountsOAuth::OauthExpires)
                .big_integer()
                .null()
                .to_owned(),
        ] {
            let mut col = col;
            m.alter_table(
                Table::alter()
                    .table(AccountsOAuth::Table)
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }
        m.create_table(
            Table::create()
                .table(UserLogins::Table)
                .if_not_exists()
                .col(pk(UserLogins::Id))
                .col(ColumnDef::new(UserLogins::UserId).integer().not_null())
                .col(ColumnDef::new(UserLogins::Provider).string().not_null())
                .col(ColumnDef::new(UserLogins::Subject).string().not_null())
                .col(ColumnDef::new(UserLogins::Email).string().null())
                .col(ts(UserLogins::CreatedAt))
                .foreign_key(&mut user_fk(UserLogins::Table, UserLogins::UserId))
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_user_logins_provider_subject")
                .table(UserLogins::Table)
                .col(UserLogins::Provider)
                .col(UserLogins::Subject)
                .unique()
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(
            Table::drop()
                .table(UserLogins::Table)
                .if_exists()
                .to_owned(),
        )
        .await?;
        for col in [
            AccountsOAuth::AuthType,
            AccountsOAuth::OauthRefresh,
            AccountsOAuth::OauthAccess,
            AccountsOAuth::OauthExpires,
        ] {
            m.alter_table(
                Table::alter()
                    .table(AccountsOAuth::Table)
                    .drop_column(col)
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }
}

struct M0003Features;

impl MigrationName for M0003Features {
    fn name(&self) -> &str {
        "m0003_features"
    }
}

fn id_col() -> ColumnDef {
    ColumnDef::new(Alias::new("id"))
        .integer()
        .not_null()
        .auto_increment()
        .primary_key()
        .to_owned()
}
fn c(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).to_owned()
}

async fn table(m: &SchemaManager<'_>, name: &str, cols: Vec<ColumnDef>) -> Result<(), DbErr> {
    let mut t = Table::create();
    t.table(Alias::new(name)).if_not_exists().col(&mut id_col());
    t.col(c("user_id").integer().not_null());
    for mut col in cols {
        t.col(&mut col);
    }
    t.foreign_key(
        ForeignKey::create()
            .from(Alias::new(name), Alias::new("user_id"))
            .to(Users::Table, Users::Id)
            .on_delete(ForeignKeyAction::Cascade),
    );
    m.create_table(t.to_owned()).await?;
    m.create_index(
        Index::create()
            .if_not_exists()
            .name(format!("idx_{name}_user"))
            .table(Alias::new(name))
            .col(Alias::new("user_id"))
            .to_owned(),
    )
    .await
}

#[async_trait]
impl MigrationTrait for M0003Features {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("identities"))
                .add_column(&mut c("notify").boolean().not_null().default(true).to_owned())
                .to_owned(),
        )
        .await?;
        let ts = |n: &str| c(n).timestamp_with_time_zone().not_null().to_owned();
        table(
            m,
            "outbox",
            vec![
                c("account_id").integer().not_null().to_owned(),
                c("payload").text().not_null().to_owned(),
                c("send_at").big_integer().not_null().to_owned(),
                c("status").string().not_null().to_owned(),
                c("error").text().null().to_owned(),
                c("subject").string().not_null().to_owned(),
                c("recipients").string().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        table(
            m,
            "snoozes",
            vec![
                c("account_id").integer().not_null().to_owned(),
                c("message_id").string().not_null().to_owned(),
                c("folder").string().not_null().to_owned(),
                c("wake_at").big_integer().not_null().to_owned(),
                c("subject").string().not_null().to_owned(),
                c("sender").string().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        table(
            m,
            "contacts",
            vec![
                c("email").string().not_null().to_owned(),
                c("name").string().null().to_owned(),
                c("times").integer().not_null().default(0).to_owned(),
                c("last_used")
                    .big_integer()
                    .not_null()
                    .default(0)
                    .to_owned(),
            ],
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_contacts_user_email")
                .table(Alias::new("contacts"))
                .col(Alias::new("user_id"))
                .col(Alias::new("email"))
                .unique()
                .to_owned(),
        )
        .await?;
        table(
            m,
            "rules",
            vec![
                c("account_id").integer().null().to_owned(),
                c("name").string().not_null().to_owned(),
                c("enabled").boolean().not_null().default(true).to_owned(),
                c("position").integer().not_null().default(0).to_owned(),
                c("conditions").text().not_null().to_owned(),
                c("actions").text().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        table(
            m,
            "templates",
            vec![
                c("name").string().not_null().to_owned(),
                c("subject").string().not_null().to_owned(),
                c("body").text().not_null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        table(
            m,
            "webhooks",
            vec![
                c("name").string().not_null().to_owned(),
                c("kind").string().not_null().to_owned(),
                c("url").text().not_null().to_owned(),
                c("secret").text().null().to_owned(),
                c("filter_to").string().null().to_owned(),
                c("account_id").integer().null().to_owned(),
                c("enabled").boolean().not_null().default(true).to_owned(),
                c("last_status").string().null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        table(
            m,
            "api_keys",
            vec![
                c("name").string().not_null().to_owned(),
                c("prefix").string().not_null().to_owned(),
                c("hash").string().not_null().unique_key().to_owned(),
                c("scopes").string().not_null().to_owned(),
                c("last_used").big_integer().null().to_owned(),
                ts("created_at"),
            ],
        )
        .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in [
            "outbox",
            "snoozes",
            "contacts",
            "rules",
            "templates",
            "webhooks",
            "api_keys",
        ] {
            m.drop_table(Table::drop().table(Alias::new(t)).if_exists().to_owned())
                .await?;
        }
        m.alter_table(
            Table::alter()
                .table(Alias::new("identities"))
                .drop_column(Alias::new("notify"))
                .to_owned(),
        )
        .await
    }
}

struct M0004Jmap;

impl MigrationName for M0004Jmap {
    fn name(&self) -> &str {
        "m0004_jmap"
    }
}

#[async_trait]
impl MigrationTrait for M0004Jmap {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // JMAP ids are strings; the app addresses messages by number, so each id gets one
        m.create_table(
            Table::create()
                .table(Alias::new("jmap_ids"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("email_id").string_len(255).not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("jmap_ids"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_jmap_ids_unique")
                .table(Alias::new("jmap_ids"))
                .col(Alias::new("account_id"))
                .col(Alias::new("email_id"))
                .unique()
                .to_owned(),
        )
        .await
    }
}

struct M0005AccountPosition;

impl MigrationName for M0005AccountPosition {
    fn name(&self) -> &str {
        "m0005_account_position"
    }
}

#[async_trait]
impl MigrationTrait for M0005AccountPosition {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("accounts"))
                .add_column(
                    ColumnDef::new(Alias::new("position"))
                        .integer()
                        .not_null()
                        .default(0)
                        .to_owned(),
                )
                .to_owned(),
        )
        .await?;
        // keep the previous id order until the user reorders
        m.get_connection()
            .execute_unprepared("UPDATE accounts SET position = id")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("accounts"))
                .drop_column(Alias::new("position"))
                .to_owned(),
        )
        .await
    }
}

struct M0006MessageIndex;

impl MigrationName for M0006MessageIndex {
    fn name(&self) -> &str {
        "m0006_message_index"
    }
}

/// Server-side list of every message (sealed summary + flags), so mailbox lists
/// load from the database instead of a live IMAP round trip.
#[async_trait]
impl MigrationTrait for M0006MessageIndex {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Alias::new("message_index"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("folder").string_len(512).not_null().to_owned())
                .col(&mut c("uid").big_integer().not_null().to_owned())
                .col(&mut c("seen").boolean().not_null().default(false).to_owned())
                .col(&mut c("flagged").boolean().not_null().default(false).to_owned())
                .col(&mut c("data").text().not_null().to_owned())
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("message_index"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_message_index_unique")
                .table(Alias::new("message_index"))
                .col(Alias::new("account_id"))
                .col(Alias::new("folder"))
                .col(Alias::new("uid"))
                .unique()
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table(Alias::new("folder_sync"))
                .if_not_exists()
                .col(&mut id_col())
                .col(&mut c("account_id").integer().not_null().to_owned())
                .col(&mut c("folder").string_len(512).not_null().to_owned())
                .col(
                    &mut c("uid_validity")
                        .big_integer()
                        .not_null()
                        .default(0)
                        .to_owned(),
                )
                .col(&mut c("ready").boolean().not_null().default(false).to_owned())
                .col(
                    &mut c("synced_at")
                        .big_integer()
                        .not_null()
                        .default(0)
                        .to_owned(),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Alias::new("folder_sync"), Alias::new("account_id"))
                        .to(Alias::new("accounts"), Alias::new("id"))
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_folder_sync_unique")
                .table(Alias::new("folder_sync"))
                .col(Alias::new("account_id"))
                .col(Alias::new("folder"))
                .unique()
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("folder_sync")).to_owned())
            .await?;
        m.drop_table(Table::drop().table(Alias::new("message_index")).to_owned())
            .await
    }
}

struct M0007IdentityCanSend;

impl MigrationName for M0007IdentityCanSend {
    fn name(&self) -> &str {
        "m0007_identity_can_send"
    }
}

#[async_trait]
impl MigrationTrait for M0007IdentityCanSend {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("identities"))
                .add_column(&mut c("can_send").boolean().not_null().default(true).to_owned())
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("identities"))
                .drop_column(Alias::new("can_send"))
                .to_owned(),
        )
        .await
    }
}

struct M0008Security;

impl MigrationName for M0008Security {
    fn name(&self) -> &str {
        "m0008_security"
    }
}

#[async_trait]
impl MigrationTrait for M0008Security {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // SQLite: one column per ALTER TABLE
        for mut col in [
            c("last_seen_at")
                .timestamp_with_time_zone()
                .null()
                .to_owned(),
            c("ip").string().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("sessions"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }
        for mut col in [
            c("totp_secret").text().null().to_owned(),
            c("totp_enabled")
                .boolean()
                .not_null()
                .default(false)
                .to_owned(),
            c("totp_backup_hashes").text().null().to_owned(),
        ] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("users"))
                    .add_column(&mut col)
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for col in ["last_seen_at", "ip"] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("sessions"))
                    .drop_column(Alias::new(col))
                    .to_owned(),
            )
            .await?;
        }
        for col in ["totp_secret", "totp_enabled", "totp_backup_hashes"] {
            m.alter_table(
                Table::alter()
                    .table(Alias::new("users"))
                    .drop_column(Alias::new(col))
                    .to_owned(),
            )
            .await?;
        }
        Ok(())
    }
}

struct M0009AdminOps;

impl MigrationName for M0009AdminOps {
    fn name(&self) -> &str {
        "m0009_admin_ops"
    }
}

#[async_trait]
impl MigrationTrait for M0009AdminOps {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Alias::new("users"))
                .add_column(
                    &mut c("email_verified_at")
                        .timestamp_with_time_zone()
                        .null()
                        .to_owned(),
                )
                .to_owned(),
        )
        .await?;

        // existing accounts are trusted (setup / admin-created / already in use)
        m.get_connection()
            .execute_unprepared(
                "UPDATE users SET email_verified_at = created_at WHERE email_verified_at IS NULL",
            )
            .await?;

        let mut t = Table::create();
        t.table(Alias::new("invites"))
            .if_not_exists()
            .col(&mut id_col())
            .col(&mut c("email").string().not_null().to_owned())
            .col(&mut c("name").string().not_null().default("").to_owned())
            .col(&mut c("token_hash").string().not_null().unique_key().to_owned())
            .col(&mut c("kind").string().not_null().default("invite").to_owned())
            .col(&mut c("is_admin").boolean().not_null().default(false).to_owned())
            .col(&mut c("created_by").integer().null().to_owned())
            .col(
                &mut c("expires_at")
                    .timestamp_with_time_zone()
                    .not_null()
                    .to_owned(),
            )
            .col(
                &mut c("accepted_at")
                    .timestamp_with_time_zone()
                    .null()
                    .to_owned(),
            )
            .col(
                &mut c("last_sent_at")
                    .timestamp_with_time_zone()
                    .null()
                    .to_owned(),
            )
            .col(
                &mut c("created_at")
                    .timestamp_with_time_zone()
                    .not_null()
                    .to_owned(),
            )
            .foreign_key(
                ForeignKey::create()
                    .from(Alias::new("invites"), Alias::new("created_by"))
                    .to(Users::Table, Users::Id)
                    .on_delete(ForeignKeyAction::SetNull),
            );
        m.create_table(t.to_owned()).await?;
        m.create_index(
            Index::create()
                .if_not_exists()
                .name("idx_invites_email")
                .table(Alias::new("invites"))
                .col(Alias::new("email"))
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Alias::new("invites")).to_owned())
            .await?;
        m.alter_table(
            Table::alter()
                .table(Alias::new("users"))
                .drop_column(Alias::new("email_verified_at"))
                .to_owned(),
        )
        .await
    }
}
