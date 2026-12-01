//! Matching incoming mail (usually delivered through a catch-all) to sender identities.

use serde::{Deserialize, Serialize};

use crate::entities::identity;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IdentityMatch {
    pub identity_id: i32,
    /// The exact address to send replies from (for wildcard identities this is
    /// the address the mail was originally sent to).
    pub address: String,
}

pub fn normalize(addr: &str) -> String {
    addr.trim()
        .trim_matches(|c| c == '<' || c == '>')
        .to_lowercase()
}

/// Strips a `+tag` from the local part: `john+news@x.com` -> `john@x.com`.
fn strip_plus(addr: &str) -> String {
    match addr.split_once('@') {
        Some((local, domain)) => {
            let local = local.split('+').next().unwrap_or(local);
            format!("{local}@{domain}")
        }
        None => addr.to_string(),
    }
}

pub fn is_wildcard(pattern: &str) -> bool {
    pattern.trim().starts_with("*@")
}

/// `pattern` is an address or `*@domain`.
pub fn matches(pattern: &str, address: &str) -> bool {
    let p = normalize(pattern);
    let a = normalize(address);
    if let Some(domain) = p.strip_prefix("*@") {
        return a
            .rsplit_once('@')
            .map(|(_, d)| d == domain)
            .unwrap_or(false);
    }
    p == a || p == strip_plus(&a)
}

/// Picks the best identity for a message. `candidates` should be ordered by how
/// reliable they are (To/Cc first, then envelope headers).
///
/// For each candidate, exact identities win over wildcards — but a later
/// envelope header (e.g. `Delivered-To: support@…` on a catch-all mailbox)
/// must not steal an earlier To/Cc address that already matched a wildcard.
pub fn find(identities: &[identity::Model], candidates: &[String]) -> Option<IdentityMatch> {
    for cand in candidates {
        let cand = normalize(cand);
        if cand.is_empty() {
            continue;
        }
        for exact_pass in [true, false] {
            for id in identities
                .iter()
                .filter(|i| is_wildcard(&i.email) != exact_pass)
            {
                if matches(&id.email, &cand) {
                    let address = if exact_pass {
                        normalize(&id.email)
                    } else {
                        cand.clone()
                    };
                    return Some(IdentityMatch {
                        identity_id: id.id,
                        address,
                    });
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(id: i32, email: &str) -> identity::Model {
        identity::Model {
            id,
            user_id: 1,
            account_id: 1,
            name: "x".into(),
            email: email.into(),
            reply_to: None,
            signature: None,
            color: "violet".into(),
            is_default: false,
            notify: true,
            can_send: true,
            created_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn matching() {
        assert!(matches("*@veyriumlabs.com", "Billing@VeyriumLabs.com"));
        assert!(!matches("*@veyriumlabs.com", "a@veyriumlabs.com.evil.io"));
        assert!(matches("john@x.com", "john+news@x.com"));
        assert!(!matches("john@x.com", "johnny@x.com"));
    }

    #[test]
    fn exact_beats_wildcard() {
        let ids = vec![ident(1, "*@x.com"), ident(2, "support@x.com")];
        let m = find(&ids, &["support@x.com".into()]).unwrap();
        assert_eq!(m.identity_id, 2);
        let m = find(&ids, &["random123@x.com".into()]).unwrap();
        assert_eq!(
            m,
            IdentityMatch {
                identity_id: 1,
                address: "random123@x.com".into()
            }
        );
        assert!(find(&ids, &["a@y.com".into()]).is_none());
    }

    #[test]
    fn to_beats_catchall_delivered_to() {
        // To: sexpebune@… then Delivered-To: support@… (mailbox) must keep sexpebune@.
        let ids = vec![ident(1, "*@mythical.systems"), ident(2, "support@mythical.systems")];
        let m = find(
            &ids,
            &[
                "sexpebune@mythical.systems".into(),
                "support@mythical.systems".into(),
            ],
        )
        .unwrap();
        assert_eq!(
            m,
            IdentityMatch {
                identity_id: 1,
                address: "sexpebune@mythical.systems".into()
            }
        );
    }
}
