use std::{env, path::PathBuf};

use anyhow::{Context, Result};
use url::Url;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    pub data_dir: PathBuf,
    pub database_url: String,
    pub public_url: Url,
    pub web_dir: PathBuf,
    pub secret_key: Option<String>,
    pub vapid_subject: Option<String>,
    pub app_name: String,
    pub google: Option<OAuthClient>,
    pub microsoft: Option<OAuthClient>,
    pub microsoft_tenant: String,
    pub github: Option<OAuthClient>,
    pub oidc: Option<OidcConfig>,
    /// Create a PeltyMail user on first SSO login when no account matches.
    pub sso_auto_register: bool,
    /// fetch sender pictures from Gravatar/Libravatar/DuckDuckGo icons (PELTYMAIL_REMOTE_AVATARS=false to disable)
    pub remote_avatars: bool,
    /// allow webhooks to private/loopback addresses (PELTYMAIL_WEBHOOK_ALLOW_PRIVATE=true)
    pub webhook_allow_private: bool,
    /// Runs inside the desktop app: one local user, no admin, no server updates.
    pub desktop: bool,
    /// Test/advanced overrides for the Google provider endpoints and servers.
    pub google_overrides: ProviderOverrides,
}

#[derive(Clone, Debug)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Clone, Debug)]
pub struct OidcConfig {
    pub issuer: String,
    pub client: OAuthClient,
    pub name: String,
    pub scopes: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProviderOverrides {
    pub auth_url: Option<String>,
    pub token_url: Option<String>,
    /// "host:port:tls|starttls|none"
    pub imap: Option<String>,
    pub smtp: Option<String>,
}

fn client(prefix: &str) -> Option<OAuthClient> {
    Some(OAuthClient {
        client_id: var(&format!("PELTYMAIL_{prefix}_CLIENT_ID"))?,
        client_secret: var(&format!("PELTYMAIL_{prefix}_CLIENT_SECRET"))?,
    })
}

/// `./web/dist` when running from a source checkout, otherwise a `web/` folder
/// next to the executable (layout of the prebuilt release archives).
fn default_web_dir() -> PathBuf {
    let dev = PathBuf::from("./web/dist");
    if dev.join("index.html").exists() {
        return dev;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("web")))
        .filter(|dir| dir.join("index.html").exists())
        .unwrap_or(dev)
}

/// URL of the database file in `data_dir`. No `//` after the scheme: what follows it is
/// read as host and port, which `C:\Users` is not.
fn sqlite_url(data_dir: &std::path::Path) -> String {
    // `%`, `?` and `#` have a meaning in a URL
    let path = data_dir
        .display()
        .to_string()
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    format!("sqlite:{path}/peltymail.db?mode=rwc")
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let data_dir = PathBuf::from(var("PELTYMAIL_DATA_DIR").unwrap_or_else(|| "./data".into()));
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("cannot create data dir {}", data_dir.display()))?;

        let database_url = var("PELTYMAIL_DATABASE_URL")
            .unwrap_or_else(|| sqlite_url(&data_dir));

        let public_url =
            var("PELTYMAIL_PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into());
        let public_url = Url::parse(public_url.trim_end_matches('/'))
            .context("PELTYMAIL_PUBLIC_URL must be a valid URL, e.g. https://mail.example.com")?;

        Ok(Self {
            desktop: false,
            bind: var("PELTYMAIL_BIND").unwrap_or_else(|| "0.0.0.0:8080".into()),
            data_dir,
            database_url,
            public_url,
            web_dir: var("PELTYMAIL_WEB_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(default_web_dir),
            secret_key: var("PELTYMAIL_SECRET_KEY"),
            vapid_subject: var("PELTYMAIL_VAPID_SUBJECT"),
            app_name: var("PELTYMAIL_APP_NAME").unwrap_or_else(|| "PeltyMail".into()),
            google: client("GOOGLE"),
            microsoft: client("MICROSOFT"),
            microsoft_tenant: var("PELTYMAIL_MICROSOFT_TENANT").unwrap_or_else(|| "common".into()),
            github: client("GITHUB"),
            oidc: match (var("PELTYMAIL_OIDC_ISSUER"), client("OIDC")) {
                (Some(issuer), Some(client)) => Some(OidcConfig {
                    issuer: issuer.trim_end_matches('/').to_string(),
                    client,
                    name: var("PELTYMAIL_OIDC_NAME").unwrap_or_else(|| "SSO".into()),
                    scopes: var("PELTYMAIL_OIDC_SCOPES")
                        .unwrap_or_else(|| "openid email profile".into()),
                }),
                _ => None,
            },
            webhook_allow_private: matches!(
                var("PELTYMAIL_WEBHOOK_ALLOW_PRIVATE").as_deref(),
                Some("true" | "1" | "yes")
            ),
            remote_avatars: !matches!(
                var("PELTYMAIL_REMOTE_AVATARS").as_deref(),
                Some("false" | "0" | "no")
            ),
            sso_auto_register: matches!(
                var("PELTYMAIL_SSO_AUTO_REGISTER").as_deref(),
                Some("true" | "1" | "yes")
            ),
            google_overrides: ProviderOverrides {
                auth_url: var("PELTYMAIL_GOOGLE_AUTH_URL"),
                token_url: var("PELTYMAIL_GOOGLE_TOKEN_URL"),
                imap: var("PELTYMAIL_GOOGLE_IMAP"),
                smtp: var("PELTYMAIL_GOOGLE_SMTP"),
            },
        })
    }

    /// Settings of the desktop app. Nothing is read from the environment, except the
    /// Google / Microsoft app ids, which can also be compiled in.
    pub fn desktop(data_dir: PathBuf, web_dir: PathBuf, port: u16, secret_key: Option<String>) -> Result<Self> {
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("cannot create data dir {}", data_dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))?;
        }
        let baked = |id: Option<&str>, secret: Option<&str>| {
            id.filter(|v| !v.is_empty()).map(|id| OAuthClient {
                client_id: id.into(),
                client_secret: secret.unwrap_or_default().into(),
            })
        };
        let from_env = |prefix: &str| {
            var(&format!("PELTYMAIL_{prefix}_CLIENT_ID")).map(|client_id| OAuthClient {
                client_id,
                client_secret: var(&format!("PELTYMAIL_{prefix}_CLIENT_SECRET")).unwrap_or_default(),
            })
        };
        Ok(Self {
            desktop: true,
            bind: format!("127.0.0.1:{port}"),
            database_url: sqlite_url(&data_dir),
            data_dir,
            public_url: Url::parse(&format!("http://localhost:{port}"))?,
            web_dir,
            secret_key,
            vapid_subject: None,
            app_name: "PeltyMail".into(),
            google: from_env("GOOGLE").or_else(|| {
                baked(
                    option_env!("PELTYMAIL_DESKTOP_GOOGLE_CLIENT_ID"),
                    option_env!("PELTYMAIL_DESKTOP_GOOGLE_CLIENT_SECRET"),
                )
            }),
            microsoft: from_env("MICROSOFT")
                .or_else(|| baked(option_env!("PELTYMAIL_DESKTOP_MICROSOFT_CLIENT_ID"), None)),
            microsoft_tenant: var("PELTYMAIL_MICROSOFT_TENANT").unwrap_or_else(|| "common".into()),
            github: None,
            oidc: None,
            sso_auto_register: false,
            remote_avatars: true,
            webhook_allow_private: false,
            google_overrides: ProviderOverrides::default(),
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.scheme() == "https"
    }

    pub fn oauth_redirect(&self, provider: &str) -> String {
        format!(
            "{}/api/oauth/{provider}/callback",
            self.public_url.as_str().trim_end_matches('/')
        )
    }

    /// Relying party id for passkeys: the host part of the public URL.
    pub fn rp_id(&self) -> String {
        self.public_url
            .host_str()
            .unwrap_or("localhost")
            .to_string()
    }
}

fn var(key: &str) -> Option<String> {
    env::var(key).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod sqlite_url_tests {
    use super::sqlite_url;
    use sea_orm::sqlx::sqlite::SqliteConnectOptions;
    use std::path::Path;

    #[test]
    fn any_data_dir_makes_a_usable_url() {
        for dir in [
            "./data",
            "/var/lib/peltymail",
            "/tmp/Application Support 100% a?b#c",
            r"C:\Users\RUNNER~1\AppData\Local\pelty desk 100%",
            r"\\server\share\mail",
            r"\\?\C:\mail",
        ] {
            let url = sqlite_url(Path::new(dir));
            // SeaORM refuses what is not a URL, SQLx then takes the path out of it
            assert!(url::Url::parse(&url).is_ok(), "{url}");
            let opts: SqliteConnectOptions = url.parse().unwrap();
            assert_eq!(opts.get_filename(), Path::new(&format!("{dir}/peltymail.db")));
        }
    }
}
