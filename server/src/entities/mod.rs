//! Database entities (SeaORM). The same schema runs on SQLite and PostgreSQL.

pub mod user {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "users")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        #[sea_orm(unique)]
        pub email: String,
        pub name: String,
        pub password_hash: Option<String>,
        pub is_admin: bool,
        /// Stable random id handed to authenticators for passkeys.
        pub webauthn_id: String,
        pub created_at: DateTimeUtc,
        /// Encrypted TOTP shared secret (AES), set while enabling / when enabled.
        #[sea_orm(column_type = "Text", nullable)]
        pub totp_secret: Option<String>,
        pub totp_enabled: bool,
        /// JSON array of argon2 hashes for one-time backup codes.
        #[sea_orm(column_type = "Text", nullable)]
        pub totp_backup_hashes: Option<String>,
        /// Set when the login email was verified (invite accept, verify link, or admin trust).
        pub email_verified_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod invite {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "invites")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub email: String,
        pub name: String,
        #[sea_orm(unique)]
        pub token_hash: String,
        /// "invite" | "verify"
        pub kind: String,
        pub is_admin: bool,
        pub created_by: Option<i32>,
        pub expires_at: DateTimeUtc,
        pub accepted_at: Option<DateTimeUtc>,
        pub last_sent_at: Option<DateTimeUtc>,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod session {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "sessions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        #[sea_orm(unique)]
        pub token_hash: String,
        pub user_agent: Option<String>,
        pub created_at: DateTimeUtc,
        pub expires_at: DateTimeUtc,
        pub last_seen_at: Option<DateTimeUtc>,
        pub ip: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod passkey {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "passkeys")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        #[sea_orm(unique)]
        pub credential_id: String,
        #[sea_orm(column_type = "Text")]
        pub data: String,
        pub created_at: DateTimeUtc,
        pub last_used_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod account {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "accounts")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        pub email: String,
        pub color: String,
        pub imap_host: String,
        pub imap_port: i32,
        /// "tls" | "starttls" | "none"
        pub imap_security: String,
        pub imap_username: String,
        #[sea_orm(column_type = "Text")]
        pub imap_password: String,
        pub smtp_host: String,
        pub smtp_port: i32,
        pub smtp_security: String,
        pub smtp_username: String,
        #[sea_orm(column_type = "Text")]
        pub smtp_password: String,
        pub accept_invalid_certs: bool,
        pub notify: bool,
        pub last_uid: i64,
        pub uid_validity: i64,
        pub created_at: DateTimeUtc,
        /// "password" | "google" | "microsoft"
        pub auth_type: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub oauth_refresh: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub oauth_access: Option<String>,
        /// Unix seconds when the access token expires.
        pub oauth_expires: Option<i64>,
        /// Sidebar / settings order (lower = higher up).
        pub position: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod identity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "identities")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: i32,
        pub name: String,
        /// Either an exact address or a wildcard like `*@example.com`.
        pub email: String,
        pub reply_to: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub signature: Option<String>,
        pub color: String,
        pub is_default: bool,
        pub created_at: DateTimeUtc,
        /// Push notifications for mail sent to this address.
        pub notify: bool,
        /// When false, identity tags inbox mail but cannot be used as From.
        pub can_send: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod push_subscription {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "push_subscriptions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        #[sea_orm(column_type = "Text")]
        pub endpoint: String,
        pub endpoint_hash: String,
        pub p256dh: String,
        pub auth: String,
        pub device_name: String,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod setting {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "settings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub key: String,
        #[sea_orm(column_type = "Text")]
        pub value: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod user_login {
    use sea_orm::entity::prelude::*;

    /// A single sign-on identity (Google, GitHub, OIDC…) attached to a user.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "user_logins")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub provider: String,
        pub subject: String,
        pub email: Option<String>,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod outbox {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "outbox")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: i32,
        #[sea_orm(column_type = "Text")]
        pub payload: String,
        /// unix seconds
        pub send_at: i64,
        /// pending | sending | failed
        pub status: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub error: Option<String>,
        pub subject: String,
        pub recipients: String,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod jmap_id {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "jmap_ids")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub email_id: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod snooze {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "snoozes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: i32,
        pub message_id: String,
        pub folder: String,
        pub wake_at: i64,
        pub subject: String,
        pub sender: String,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod contact {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "contacts")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub email: String,
        pub name: Option<String>,
        pub times: i32,
        pub last_used: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod rule {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "rules")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: Option<i32>,
        pub name: String,
        pub enabled: bool,
        pub position: i32,
        #[sea_orm(column_type = "Text")]
        pub conditions: String,
        #[sea_orm(column_type = "Text")]
        pub actions: String,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod template {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "templates")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        pub subject: String,
        #[sea_orm(column_type = "Text")]
        pub body: String,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod webhook {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "webhooks")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        /// discord | generic
        pub kind: String,
        #[sea_orm(column_type = "Text")]
        pub url: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub secret: Option<String>,
        pub filter_to: Option<String>,
        pub account_id: Option<i32>,
        pub enabled: bool,
        pub last_status: Option<String>,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod api_key {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "api_keys")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        pub prefix: String,
        #[sea_orm(unique)]
        pub hash: String,
        /// comma separated: send, read
        pub scopes: String,
        pub last_used: Option<i64>,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod message_index {
    use sea_orm::entity::prelude::*;

    /// One row per message per folder; `data` is the sealed JSON summary.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "message_index")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub folder: String,
        pub uid: i64,
        pub seen: bool,
        pub flagged: bool,
        #[sea_orm(column_type = "Text")]
        pub data: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod folder_sync {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "folder_sync")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub folder: String,
        pub uid_validity: i64,
        /// A full pass finished: lists for this folder can be served from the index.
        pub ready: bool,
        pub synced_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub use account::Entity as Account;
pub use api_key::Entity as ApiKey;
pub use contact::Entity as Contact;
pub use folder_sync::Entity as FolderSync;
pub use identity::Entity as Identity;
pub use invite::Entity as Invite;
pub use jmap_id::Entity as JmapId;
pub use message_index::Entity as MessageIndex;
pub use outbox::Entity as Outbox;
pub use passkey::Entity as Passkey;
pub use push_subscription::Entity as PushSubscription;
pub use rule::Entity as Rule;
pub use session::Entity as Session;
pub use setting::Entity as Setting;
pub use snooze::Entity as Snooze;
pub use template::Entity as Template;
pub use user::Entity as User;
pub use user_login::Entity as UserLogin;
pub use webhook::Entity as Webhook;
