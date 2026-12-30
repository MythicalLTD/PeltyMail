//! Database entities (SeaORM). The same schema runs on SQLite and PostgreSQL.
pub mod custom_role {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "custom_roles")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        #[sea_orm(unique)]
        pub name: String,
        pub description: String,
        #[sea_orm(column_type = "Text")]
        pub permissions: String,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}
pub mod audit_log {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "audit_logs")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub actor_id: i32,
        pub actor_email: String,
        pub method: String,
        pub path: String,
        pub status: Option<i32>,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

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
        pub admin_role: String,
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
        #[sea_orm(column_type = "Text", nullable)]
        pub webmail_url: Option<String>,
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

pub mod ews_mail_id {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "ews_mail_ids")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub item_id: String,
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

pub mod note {
    use sea_orm::entity::prelude::*;

    /// Title, folder and text are sealed.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        /// Made by the client, so that notes can be written offline.
        pub key: String,
        #[sea_orm(column_type = "Text")]
        pub title: String,
        #[sea_orm(column_type = "Text")]
        pub folder: String,
        #[sea_orm(column_type = "Text")]
        pub body: String,
        pub pinned: bool,
        /// 0 = normal, 1 = in the trash, 2 = gone (kept without text, so that other devices hear of it)
        pub state: i32,
        /// Counts the changes, to notice when two devices changed the same note.
        pub rev: i32,
        /// Position in the user's list of changes.
        pub seq: i64,
        pub public_token: Option<String>,
        pub public_theme: String,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod note_version {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "note_versions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub note_id: i32,
        #[sea_orm(column_type = "Text")]
        pub title: String,
        #[sea_orm(column_type = "Text")]
        pub body: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod note_file {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "note_files")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub key: String,
        #[sea_orm(column_type = "Text")]
        pub name: String,
        pub mime: String,
        pub size: i64,
        /// Sealed.
        #[sea_orm(column_type = "Blob")]
        pub data: Vec<u8>,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod smime_cert {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "smime_certs")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub fingerprint: String,
        /// Base64, one per line: the certificate, then the authorities above it.
        #[sea_orm(column_type = "Text")]
        pub certs: String,
        /// Sealed. Only for the user's own certificates.
        #[sea_orm(column_type = "Text", nullable)]
        pub private_key: Option<String>,
        pub created_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod followup {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "followups")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: i32,
        /// Without the angle brackets, like `thread_root`.
        #[sea_orm(column_type = "Text")]
        pub message_id: String,
        #[sea_orm(column_type = "Text")]
        pub thread_root: String,
        #[sea_orm(column_type = "Text")]
        pub subject: String,
        #[sea_orm(column_type = "Text")]
        pub recipients: String,
        pub sent_at: i64,
        pub due_at: i64,
        pub reminded: bool,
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
        pub phone: Option<String>,
        pub org: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub notes: Option<String>,
        pub avatar_url: Option<String>,
        pub source: String,
        pub external_id: Option<String>,
        pub source_id: Option<i32>,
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
        #[sea_orm(column_type = "Text", nullable)]
        pub search_text: Option<String>,
        pub msg_date: Option<i64>,
        pub has_attachment: bool,
        pub from_addr: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub to_addrs: Option<String>,
        /// Inbox tab (`mail::category`); empty until the message was looked at, and for
        /// folders that are never sorted (Sent, Junk, Trash, Drafts).
        pub category: Option<String>,
        /// How its mailing list can be left: "one_click", "mail" or "page".
        pub unsubscribe: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

/// What a user decided about a sender: the inbox tab, and when they unsubscribed.
pub mod mail_sender {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mail_senders")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        /// Lowercase.
        pub address: String,
        pub category: Option<String>,
        pub unsubscribed_at: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod calendar {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "calendars")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        pub color: String,
        pub source: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub external_url: Option<String>,
        pub external_id: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub sync_token: Option<String>,
        pub account_id: Option<i32>,
        pub auth_user: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub auth_pass: Option<String>,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod event {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "events")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub calendar_id: i32,
        pub uid: String,
        pub summary: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub description: Option<String>,
        pub location: Option<String>,
        pub start_at: i64,
        pub end_at: i64,
        pub all_day: bool,
        pub tzid: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub rrule: Option<String>,
        #[sea_orm(column_type = "Text")]
        pub attendees: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub raw_ics: Option<String>,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod contact_source {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "contact_sources")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub kind: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub url: Option<String>,
        pub account_id: Option<i32>,
        #[sea_orm(column_type = "Text", nullable)]
        pub sync_token: Option<String>,
        pub auth_user: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub auth_pass: Option<String>,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod label {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "labels")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub account_id: Option<i32>,
        pub name: String,
        pub color: String,
        pub keyword: String,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod message_label {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "message_labels")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub folder: String,
        pub uid: i64,
        pub label_id: i32,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod pgp_pubkey {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "pgp_pubkeys")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub email: String,
        pub fingerprint: String,
        #[sea_orm(column_type = "Text")]
        pub armored: String,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod shared_mailbox {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "shared_mailboxes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub user_id: i32,
        pub can_write: bool,
        pub can_send: bool,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod message_assignment {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "message_assignments")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub folder: String,
        pub uid: i64,
        pub assignee_id: i32,
        pub status: String,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod message_note {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "message_notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub folder: String,
        pub uid: i64,
        pub author_id: i32,
        #[sea_orm(column_type = "Text")]
        pub body: String,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod saved_search {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "saved_searches")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        pub name: String,
        #[sea_orm(column_type = "Text")]
        pub query: String,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod vacation_setting {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "vacation_settings")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub enabled: bool,
        pub subject: String,
        #[sea_orm(column_type = "Text")]
        pub body: String,
        pub start_at: Option<i64>,
        pub end_at: Option<i64>,
        pub reply_interval_hours: i32,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod vacation_reply {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "vacation_replies")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub account_id: i32,
        pub sender_email: String,
        pub last_at: i64,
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

pub mod task_list {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "task_lists")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        /// "tasks" | "memos"
        pub kind: String,
        pub name: String,
        pub color: String,
        /// "local" | "caldav" | "google" | "microsoft" | "exchange"
        pub source: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub external_url: Option<String>,
        /// Remote list id (Google Tasks / Microsoft To Do).
        #[sea_orm(column_type = "Text", nullable)]
        pub external_id: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub sync_token: Option<String>,
        pub account_id: Option<i32>,
        pub auth_user: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub auth_pass: Option<String>,
        pub created_at: DateTimeUtc,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}
pub mod task {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "tasks")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub list_id: i32,
        /// iCal UID, or the provider's id once pushed / synced.
        pub uid: String,
        pub title: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub notes: Option<String>,
        /// Unix seconds (date-only due dates are UTC midnight).
        pub due_at: Option<i64>,
        pub completed: bool,
        pub completed_at: Option<i64>,
        /// iCalendar PRIORITY: 0 none, 1-4 high, 5 normal, 6-9 low.
        pub priority: i32,
        #[sea_orm(column_type = "Text", nullable)]
        pub raw_ics: Option<String>,
        /// CalDAV object URL or provider id; `None` until the item exists remotely.
        #[sea_orm(column_type = "Text", nullable)]
        pub remote_href: Option<String>,
        pub created_at: i64,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}
pub mod memo {
    use sea_orm::entity::prelude::*;
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "memos")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub list_id: i32,
        pub uid: String,
        pub title: String,
        #[sea_orm(column_type = "Text", nullable)]
        pub body: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub raw_ics: Option<String>,
        /// CalDAV object URL or provider id; `None` until the item exists remotely.
        #[sea_orm(column_type = "Text", nullable)]
        pub remote_href: Option<String>,
        pub created_at: i64,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ai_chat {
    use sea_orm::entity::prelude::*;

    /// Title and data (see `ai::chat::Data`) are sealed.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "ai_chats")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        #[sea_orm(column_type = "Text")]
        pub title: String,
        #[sea_orm(column_type = "Text")]
        pub data: String,
        pub updated_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod device_cache {
    use sea_orm::entity::prelude::*;

    /// Only used by the desktop app, whose whole database is encrypted.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "device_cache")]
    pub struct Model {
        /// Address of the connected server, "" for the mailboxes on this computer.
        #[sea_orm(primary_key, auto_increment = false)]
        pub place: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub store: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub key: String,
        #[sea_orm(column_type = "Text")]
        pub value: String,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ai_summary {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "ai_summaries")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub user_id: i32,
        /// Of what was summarized, by which model and for whose wishes.
        pub hash: String,
        /// Sealed.
        #[sea_orm(column_type = "Text")]
        pub text: String,
        pub created_at: i64,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ai_vector {
    use sea_orm::entity::prelude::*;

    /// What a mail is about, as numbers. Goes away together with its row in `message_index`.
    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "ai_vectors")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub index_id: i32,
        pub account_id: i32,
        pub model: String,
        /// Sealed, one signed byte per dimension.
        pub data: Vec<u8>,
    }
    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

pub use account::Entity as Account;
pub use ai_chat::Entity as AiChat;
pub use ai_summary::Entity as AiSummary;
pub use device_cache::Entity as DeviceCache;
pub use ai_vector::Entity as AiVector;
pub use api_key::Entity as ApiKey;
pub use calendar::Entity as Calendar;
pub use contact::Entity as Contact;
pub use contact_source::Entity as ContactSource;
pub use event::Entity as Event;
pub use folder_sync::Entity as FolderSync;
pub use followup::Entity as Followup;
pub use note::Entity as Note;
pub use note_file::Entity as NoteFile;
pub use note_version::Entity as NoteVersion;
pub use smime_cert::Entity as SmimeCert;
pub use identity::Entity as Identity;
pub use invite::Entity as Invite;
pub use jmap_id::Entity as JmapId;
pub use label::Entity as Label;
pub use memo::Entity as Memo;
pub use message_assignment::Entity as MessageAssignment;
pub use mail_sender::Entity as MailSender;
pub use message_index::Entity as MessageIndex;
pub use message_label::Entity as MessageLabel;
pub use message_note::Entity as MessageNote;
pub use outbox::Entity as Outbox;
pub use passkey::Entity as Passkey;
pub use pgp_pubkey::Entity as PgpPubkey;
pub use push_subscription::Entity as PushSubscription;
pub use rule::Entity as Rule;
pub use saved_search::Entity as SavedSearch;
pub use session::Entity as Session;
pub use setting::Entity as Setting;
pub use shared_mailbox::Entity as SharedMailbox;
pub use snooze::Entity as Snooze;
pub use task::Entity as Task;
pub use task_list::Entity as TaskList;
pub use template::Entity as Template;
pub use user::Entity as User;
pub use user_login::Entity as UserLogin;
pub use vacation_reply::Entity as VacationReply;
pub use vacation_setting::Entity as VacationSetting;
pub use webhook::Entity as Webhook;
