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
        ]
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
                .col(&mut c("uid_validity").big_integer().not_null().default(0).to_owned())
                .col(&mut c("ready").boolean().not_null().default(false).to_owned())
                .col(&mut c("synced_at").big_integer().not_null().default(0).to_owned())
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
        m.drop_table(Table::drop().table(Alias::new("folder_sync")).to_owned()).await?;
        m.drop_table(Table::drop().table(Alias::new("message_index")).to_owned()).await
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
            c("last_seen_at").timestamp_with_time_zone().null().to_owned(),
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
            c("totp_enabled").boolean().not_null().default(false).to_owned(),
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
            .col(&mut c("expires_at").timestamp_with_time_zone().not_null().to_owned())
            .col(&mut c("accepted_at").timestamp_with_time_zone().null().to_owned())
            .col(&mut c("last_sent_at").timestamp_with_time_zone().null().to_owned())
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
