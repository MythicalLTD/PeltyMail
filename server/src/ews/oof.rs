//! Out-of-office, kept on the Exchange server: it answers even while PeltyMail is off,
//! and Outlook shows and edits the same settings.
use super::{Creds, Node, call, fmt_utc, parse_utc, x};
use crate::error::{AppError, AppResult};

#[derive(Clone, Debug, PartialEq)]
pub struct Oof {
    /// `Disabled`, `Enabled` or `Scheduled`.
    pub state: String,
    /// Who outside the organisation gets a reply: `None`, `Known` (contacts) or `All`.
    pub audience: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// HTML
    pub internal: String,
    pub external: String,
}

fn reply<'a>(body: &'a Node, op: &str) -> AppResult<&'a Node> {
    let r = body
        .find(op)
        .ok_or_else(|| AppError::upstream("Exchange: incomplete out-of-office response"))?;
    let m = r.child("ResponseMessage");
    if m.and_then(|m| m.attr("ResponseClass")) != Some("Success") {
        let text = m
            .and_then(|m| m.text_of("MessageText").or_else(|| m.text_of("ResponseCode")))
            .unwrap_or_else(|| "out-of-office request failed".into());
        return Err(AppError::upstream(format!("Exchange: {text}")));
    }
    Ok(r)
}

fn parse(r: &Node) -> AppResult<Oof> {
    let s = r
        .child("OofSettings")
        .ok_or_else(|| AppError::upstream("Exchange: incomplete out-of-office response"))?;
    let when = |k: &str| s.child("Duration").and_then(|d| d.text_of(k)).and_then(|t| parse_utc(&t));
    let message = |k: &str| s.child(k).and_then(|m| m.text_of("Message")).unwrap_or_default();
    Ok(Oof {
        state: s.text_of("OofState").unwrap_or_else(|| "Disabled".into()),
        audience: s.text_of("ExternalAudience").unwrap_or_else(|| "None".into()),
        start: when("StartTime"),
        end: when("EndTime"),
        internal: message("InternalReply"),
        external: message("ExternalReply"),
    })
}

pub async fn get(c: &Creds, email: &str) -> AppResult<Oof> {
    let body = call(c, &format!("<m:GetUserOofSettingsRequest><t:Mailbox><t:Address>{}</t:Address></t:Mailbox></m:GetUserOofSettingsRequest>", x(email))).await?;
    parse(reply(&body, "GetUserOofSettingsResponse")?)
}

pub async fn set(c: &Creds, email: &str, o: &Oof) -> AppResult<()> {
    let body = call(c, &set_request(email, o)).await?;
    reply(&body, "SetUserOofSettingsResponse")?;
    Ok(())
}

fn set_request(email: &str, o: &Oof) -> String {
    let duration = match (o.start, o.end) {
        (Some(a), Some(b)) => format!(
            "<t:Duration><t:StartTime>{}</t:StartTime><t:EndTime>{}</t:EndTime></t:Duration>",
            fmt_utc(a),
            fmt_utc(b)
        ),
        _ => String::new(),
    };
    format!(
        "<m:SetUserOofSettingsRequest><t:Mailbox><t:Address>{}</t:Address></t:Mailbox><t:UserOofSettings><t:OofState>{}</t:OofState><t:ExternalAudience>{}</t:ExternalAudience>{duration}<t:InternalReply><t:Message>{}</t:Message></t:InternalReply><t:ExternalReply><t:Message>{}</t:Message></t:ExternalReply></t:UserOofSettings></m:SetUserOofSettingsRequest>",
        x(email), x(&o.state), x(&o.audience), x(&o.internal), x(&o.external)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ews::parse_xml;

    #[test]
    fn settings_round_trip() {
        let o = Oof {
            state: "Scheduled".into(),
            audience: "Known".into(),
            start: Some(0),
            end: Some(3600),
            internal: "<p>Away &amp; offline</p>".into(),
            external: "x".into(),
        };
        let xml = set_request("a&b@example.test", &o)
            .replace("UserOofSettings>", "OofSettings>")
            .replace("SetOofSettingsRequest", "R");
        let doc = parse_xml(&xml).unwrap();
        fn holder(n: &Node) -> Option<&Node> {
            if n.child("OofSettings").is_some() { Some(n) } else { n.children.iter().find_map(holder) }
        }
        assert_eq!(parse(holder(&doc).unwrap()).unwrap(), o);
        let bad = parse_xml(r#"<B><GetUserOofSettingsResponse><ResponseMessage ResponseClass="Error"><MessageText>no</MessageText></ResponseMessage></GetUserOofSettingsResponse></B>"#).unwrap();
        assert!(reply(&bad, "GetUserOofSettingsResponse").is_err());
    }
}
