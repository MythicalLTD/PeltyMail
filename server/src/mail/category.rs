//! Which inbox tab a mail belongs to, and how to leave a mailing list.
//!
//! Decided from the headers and the sender alone: nothing is sent anywhere and the text of the
//! mail is not looked at. When in doubt a mail counts as written by a person, so nothing
//! important hides in a tab nobody opens. What the user chose for a sender always wins.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use regex::Regex;
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QuerySelect, QueryTrait};

use super::parse::Summary;
use crate::{
    entities::{Contact, MailSender, contact, mail_sender, message_index},
    error::{AppError, AppResult},
    state::AppState,
};

pub const PEOPLE: &str = "people";
pub const NEWSLETTERS: &str = "newsletters";
pub const RECEIPTS: &str = "receipts";
pub const NOTIFICATIONS: &str = "notifications";
pub const ALL: [&str; 4] = [PEOPLE, NEWSLETTERS, RECEIPTS, NOTIFICATIONS];

/// The known name for user input.
pub fn parse(name: &str) -> AppResult<&'static str> {
    ALL.into_iter().find(|c| *c == name).ok_or_else(|| AppError::bad("unknown category"))
}

/// Addresses nobody reads: `no-reply@`, `mailer-daemon@`, `bounces+123@`…
static NO_REPLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*[-_.+])?(no[-_.]?reply|do[-_.]?not[-_.]?reply|nao[-_.]?responda|nicht[-_.]?antworten|ne[-_.]?pas[-_.]?repondre|mailer-daemon|postmaster|bounces?)([-_.+\d].*)?$").unwrap()
});
/// Addresses that only report something.
static REPORTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*[-_.+])?(notifications?|notificari|notify|alerts?|alerte|security|securitate|system|monitoring|root|cron|account-security|verify|verification)([-_.+\d].*)?$").unwrap()
});
static MARKETING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*[-_.+])?(newsletters?|news|noutati|marketing|promos?|promotions?|promotii|offers?|oferte|deals|digest|campaigns?)([-_.+\d].*)?$").unwrap()
});
/// Addresses of shops and billing systems.
static BILLING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.*[-_.+])?(invoices?|invoicing|billing|receipts?|orders?|order-update|shipping|shipment|tracking|delivery|facturi|factura|facturare|comenzi|comanda|livrari|livrare|rechnung|payments?|plati)([-_.+\d].*)?$").unwrap()
});
/// Subjects of receipts and orders. Whole phrases: "order now, 50% off" is an advert.
static PURCHASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(",
        // English
        r"\b(your|new) (invoice|receipt|order|purchase|payment|booking|reservation|tickets?|shipment|package|parcel|delivery)\b",
        r"|\binvoice\b.*(\d|\bfrom\b|\bready\b|\bavailable\b|\bdue\b)|\breceipt (for|from)\b|\bpayment (received|confirm|success|due|failed|receipt)",
        r"|\border (confirm|number|no\b|#|\d|received|shipped|update|placed)|\b(booking|reservation) (confirm|#|\d)",
        r"|\b(has|have) (been )?(shipped|dispatched|delivered)\b|\bout for delivery\b|\btracking (number|code)\b",
        // Romanian
        r"|\bfactur(a|ă|ii|i)\b|\bcom(anda|enzii) (ta|dvs|dumneavoastr|dumitale|cu num|nr|#|\d|a fost|este|num)|\bconfirmare(a)? (de )?(comand|comenzii|plat|pl[aă][tț]|rezerv)",
        r"|\bplata (a fost|ta|dvs|dumneavoastr)|\bbon(ul)? fiscal\b|\bchitan[tț]|\bAWB\b|\bcoletul?\b|\bcomand[aă] (nou[aă]|livrat|expediat|plasat|#|\d)|\brezervarea ta\b",
        // German, French, Spanish, Italian
        r"|\brechnung\b|\b(ihre|deine) (bestellung|zahlung|buchung|lieferung)\b|\bbestellbest(ä|ae)tigung|\bversandbest(ä|ae)tigung",
        r"|\b(votre|ta) (facture|commande|livraison|r[eé]servation)\b|\btu (pedido|factura|compra|reserva)\b|\bsu (pedido|factura|compra)\b",
        r"|\b(il tuo|la tua) (ordine|fattura|ricevuta|prenotazione)\b",
        r")",
    ))
    .unwrap()
});
static REPORT_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(\b(verification|security|confirmation|login|sign-?in|one-?time|access) (code|alert|link)\b|\bverify your\b|\bconfirm your (e-?mail|account|address)",
        r"|\b(new|unusual) (sign-?in|login|device)\b|\bpassword (reset|changed|was)|\breset your password\b|\bpasscode\b|\b2FA\b",
        r"|\bcod(ul)? (de|t[aă]u) (verificare|confirmare|securitate|acces)|\bresetare(a)? parol|\bconfirm[aă] (adresa|contul)|\bautentificare nou[aă]|\balert[aă] de securitate",
        r"|\bbest(ä|ae)tigungscode\b|\bcode de v[eé]rification\b|\bc[oó]digo de verificaci[oó]n\b)",
    ))
    .unwrap()
});

/// `known`: the sender is in the user's contacts.
pub fn classify(s: &Summary, known: bool) -> &'static str {
    let Some(from) = &s.from else { return PEOPLE };
    let local = from.address.split('@').next().unwrap_or_default();
    let h = |n: &str| s.headers.get(n).map(|v| v.to_ascii_lowercase());
    let no_reply = NO_REPLY.is_match(local);
    if known && !no_reply {
        return PEOPLE;
    }
    let auto = h("auto-submitted").is_some_and(|v| !v.starts_with("no"));
    let listed = h("list-id").is_some() || h("list-unsubscribe").is_some();
    let bulk = h("precedence").is_some_and(|v| ["bulk", "list", "junk"].contains(&v.trim()));
    let (reports, billing, marketing) = (REPORTS.is_match(local), BILLING.is_match(local), MARKETING.is_match(local));
    // a group of people writing to each other, such as a team's address
    if !(no_reply || auto || reports || billing || marketing) && h("list-post").is_some_and(|v| v.contains("mailto:")) {
        return PEOPLE;
    }
    if !(no_reply || auto || listed || bulk || reports || billing || marketing) {
        return PEOPLE;
    }
    if PURCHASE.is_match(&s.subject) || (billing && !marketing && !listed) {
        RECEIPTS
    } else if auto || reports || REPORT_SUBJECT.is_match(&s.subject) {
        NOTIFICATIONS
    } else if listed || bulk || marketing {
        NEWSLETTERS
    } else {
        NOTIFICATIONS
    }
}

// ----------------------------------------------------------------- unsubscribing

/// What a mail offers for leaving its list.
#[derive(Default, Debug, PartialEq)]
pub struct Leave {
    /// RFC 8058: a plain request is enough.
    pub one_click: Option<String>,
    /// `mailto:` address, as written.
    pub mail: Option<String>,
    /// A page where the reader has to do something.
    pub page: Option<String>,
}

impl Leave {
    pub fn from_headers(h: &HashMap<String, String>) -> Self {
        let mut out = Leave::default();
        let Some(list) = h.get("list-unsubscribe") else { return out };
        let post = h
            .get("list-unsubscribe-post")
            .is_some_and(|v| v.replace(' ', "").eq_ignore_ascii_case("List-Unsubscribe=One-Click"));
        for part in list.split('<').skip(1) {
            let Some((uri, _)) = part.split_once('>') else { continue };
            // long links are folded over several lines
            let uri: String = uri.split_whitespace().collect();
            let Ok(u) = url::Url::parse(&uri) else { continue };
            match u.scheme() {
                "https" if post => _ = out.one_click.get_or_insert(uri.clone()),
                "mailto" if u.path().contains('@') || u.path().contains("%40") => _ = out.mail.get_or_insert(uri.clone()),
                _ => {}
            }
            if matches!(u.scheme(), "http" | "https") {
                out.page.get_or_insert(uri);
            }
        }
        out
    }

    /// Kept with the message, so the list of newsletters can say what is possible.
    pub fn way(&self) -> Option<&'static str> {
        if self.one_click.is_some() {
            Some("one_click")
        } else if self.mail.is_some() {
            Some("mail")
        } else {
            self.page.as_ref().map(|_| "page")
        }
    }
}

// ------------------------------------------------------------- choices of the user

/// The user's own choices and contacts, for mail that is listed live.
pub struct Senders {
    chosen: HashMap<String, String>,
    known: HashSet<String>,
}

impl Senders {
    pub async fn load(state: &AppState, user_id: i32) -> AppResult<Self> {
        let chosen = MailSender::find()
            .filter(mail_sender::Column::UserId.eq(user_id))
            .all(&state.db)
            .await?
            .into_iter()
            .filter_map(|r| Some((r.address, r.category?)))
            .collect();
        Ok(Self { chosen, known: known(state, user_id).await? })
    }

    pub fn category<'a>(&'a self, s: &'a Summary) -> &'a str {
        let address = s.from.as_ref().map(|a| a.address.to_lowercase()).unwrap_or_default();
        match (self.chosen.get(&address), &s.category) {
            (Some(c), _) => c,
            (None, Some(c)) => c,
            (None, None) => classify(s, self.known.contains(&address)),
        }
    }

    /// Writes the tab into each message. Not for Exchange lists without headers.
    pub fn label(&self, list: &mut [Summary]) {
        for m in list {
            m.category = Some(self.category(m).to_string());
        }
    }
}

/// Everybody in the user's contacts.
pub async fn known(state: &AppState, user_id: i32) -> AppResult<HashSet<String>> {
    Ok(Contact::find()
        .select_only()
        .column(contact::Column::Email)
        .filter(contact::Column::UserId.eq(user_id))
        .into_tuple::<String>()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|e| e.to_lowercase())
        .collect())
}

/// Indexed mail that belongs in this tab for this user. Mail not sorted yet counts as people.
pub fn only(user_id: i32, category: &str) -> Condition {
    let moved = |to: Condition| {
        MailSender::find()
            .select_only()
            .column(mail_sender::Column::Address)
            .filter(mail_sender::Column::UserId.eq(user_id))
            .filter(to)
            .into_query()
    };
    let mut sorted = Condition::any().add(message_index::Column::Category.eq(category));
    if category == PEOPLE {
        sorted = sorted.add(message_index::Column::Category.is_null());
    }
    let here = Condition::all().add(mail_sender::Column::Category.eq(category));
    let anywhere = Condition::all().add(mail_sender::Column::Category.is_not_null());
    Condition::any().add(message_index::Column::FromAddr.in_subquery(moved(here))).add(
        Condition::all().add(sorted).add(
            Condition::any()
                .add(message_index::Column::FromAddr.is_null())
                .add(message_index::Column::FromAddr.not_in_subquery(moved(anywhere))),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::parse::{Flags, SummaryInput, summary};

    fn mail(raw: &str) -> Summary {
        let raw = format!("{}\r\n\r\n", raw.trim().replace('\n', "\r\n"));
        summary(
            SummaryInput { uid: 1, raw_header: raw.as_bytes(), flags: Flags::default(), size: 0, internal_date: None, text_part: None },
            &[],
        )
    }

    #[test]
    fn sorts_by_headers_and_sender() {
        let cases = [
            (PEOPLE, "From: Ana Pop <ana@example.org>\nSubject: Factura pe mai"),
            (PEOPLE, "From: Bo <bo@corp.test>\nSubject: Re: plan\nList-Id: <team.corp.test>\nList-Unsubscribe: <mailto:team+unsubscribe@corp.test>\nList-Post: <mailto:team@corp.test>\nPrecedence: list"),
            (NEWSLETTERS, "From: Shop <hello@shop.test>\nSubject: Order now, 50% off\nList-Unsubscribe: <https://shop.test/u>"),
            (NEWSLETTERS, "From: Writer <writer@substack.test>\nSubject: Weekly letter\nList-Id: <w.substack.test>\nList-Post: <https://w.substack.test/p/1>\nList-Unsubscribe: <https://w.substack.test/u>"),
            (NEWSLETTERS, "From: Shop <noreply@shop.test>\nSubject: Noua colecție\nList-Unsubscribe: <https://shop.test/u>"),
            (RECEIPTS, "From: Shop <noreply@shop.test>\nSubject: Comanda ta a fost expediată\nList-Unsubscribe: <https://shop.test/u>"),
            (RECEIPTS, "From: Curier <no-reply@curier.test>\nSubject: AWB 12345 este în livrare"),
            (RECEIPTS, "From: Power Co <billing@power.test>\nSubject: Luna mai"),
            (RECEIPTS, "From: Store <auto@store.test>\nSubject: Your receipt from Store\nAuto-Submitted: auto-generated"),
            (NOTIFICATIONS, "From: Git <notifications@git.test>\nSubject: [repo] Fix (#12)\nList-Id: <repo.git.test>\nList-Unsubscribe: <https://git.test/u>\nPrecedence: list"),
            (NOTIFICATIONS, "From: Bank <no-reply@bank.test>\nSubject: Codul de verificare"),
            (NOTIFICATIONS, "From: App <hi@app.test>\nSubject: Verify your address\nList-Unsubscribe: <https://app.test/u>"),
            (PEOPLE, "Subject: no sender"),
        ];
        for (want, raw) in cases {
            assert_eq!(classify(&mail(raw), false), want, "{raw}");
        }
        // somebody you write to stays in front; an address nobody reads does not
        assert_eq!(classify(&mail(cases[2].1), true), PEOPLE);
        assert_eq!(classify(&mail(cases[4].1), true), NEWSLETTERS);
        // a person whose name merely contains a word
        assert_eq!(classify(&mail("From: <newsome@example.org>\nSubject: Hi"), false), PEOPLE);
    }

    #[test]
    fn ways_to_leave() {
        let leave = |raw: &str| Leave::from_headers(&mail(&format!("From: a@b.test\n{raw}")).headers);
        let l = leave("List-Unsubscribe: <mailto:out@b.test?subject=stop>,\n <https://b.test/u?\n id=1>\nList-Unsubscribe-Post: List-Unsubscribe=One-Click");
        assert_eq!(l.way(), Some("one_click"));
        assert_eq!(l.one_click.as_deref(), Some("https://b.test/u?id=1"));
        assert_eq!(l.mail.as_deref(), Some("mailto:out@b.test?subject=stop"));
        // without the second header the link is a page; one click also needs https
        assert_eq!(leave("List-Unsubscribe: <https://b.test/u>").way(), Some("page"));
        assert_eq!(leave("List-Unsubscribe: <http://b.test/u>\nList-Unsubscribe-Post: List-Unsubscribe=One-Click").way(), Some("page"));
        assert_eq!(leave("List-Unsubscribe: <javascript:alert(1)>, <file:///etc/passwd>, <mailto:>").way(), None);
        assert_eq!(leave("Subject: x").way(), None);
    }
}
