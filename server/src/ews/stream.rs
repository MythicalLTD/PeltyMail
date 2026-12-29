//! Inbox notifications over one long-lived response (GetStreamingEvents). It only says
//! that something changed; the caller looks up what.
use super::{Creds, Extra, call_with, http_client, messages};
use crate::error::{AppError, AppResult};
use std::time::Duration;

/// Exchange closes the stream itself after this long (30 is the most it accepts).
const MINUTES: u64 = 29;
const EVENTS: [&str; 5] =
    ["NewMailEvent", "CreatedEvent", "ModifiedEvent", "MovedEvent", "DeletedEvent"];

pub enum Next {
    Changed,
    Quiet,
    Closed,
}

pub struct Stream {
    res: reqwest::Response,
    buf: Vec<u8>,
    alive: bool,
}

pub async fn open(c: &Creds) -> AppResult<Stream> {
    let types: String = EVENTS.iter().map(|e| format!("<t:EventType>{e}</t:EventType>")).collect();
    let client = http_client(c.accept_invalid_certs, false)?;
    let (body, cookie) = call_with(c, &client, &format!(r#"<m:Subscribe><m:StreamingSubscriptionRequest><t:FolderIds><t:DistinguishedFolderId Id="inbox"/></t:FolderIds><t:EventTypes>{types}</t:EventTypes></m:StreamingSubscriptionRequest></m:Subscribe>"#)).await?;
    let id = messages(&body)
        .into_iter()
        .next()
        .ok_or_else(|| AppError::upstream("Exchange: empty subscription response"))??
        .text_of("SubscriptionId")
        .ok_or_else(|| AppError::upstream("Exchange: no subscription id"))?;
    let request = format!("<m:GetStreamingEvents><m:SubscriptionIds><t:SubscriptionId>{}</t:SubscriptionId></m:SubscriptionIds><m:ConnectionTimeout>{MINUTES}</m:ConnectionTimeout></m:GetStreamingEvents>", super::x(&id));
    let res = super::post(
        &client,
        &c.url,
        &c.login,
        &c.password,
        "text/xml; charset=utf-8",
        &super::envelope(&request),
        &Extra { timeout: Some(Duration::from_secs((MINUTES + 5) * 60)), cookie },
    )
    .await?;
    if !res.status().is_success() {
        return Err(AppError::upstream(format!("Exchange notifications: HTTP {}", res.status())));
    }
    Ok(Stream { res, buf: vec![], alive: false })
}

impl Stream {
    /// Waits up to `max` for a change. An error means notifications don't work here.
    pub async fn next(&mut self, max: Duration) -> AppResult<Next> {
        let deadline = tokio::time::Instant::now() + max;
        loop {
            match take(&mut self.buf)? {
                Some(next) => return Ok(next),
                None => {}
            }
            match tokio::time::timeout_at(deadline, self.res.chunk()).await {
                // Exchange answers at once and then sends heartbeats. Total silence means a
                // proxy in between holds the response back.
                Err(_) if !self.alive => {
                    return Err(AppError::upstream("Exchange notifications: nothing received"));
                }
                Err(_) => return Ok(Next::Quiet),
                Ok(Ok(Some(chunk))) => {
                    self.alive = true;
                    self.buf.extend_from_slice(&chunk);
                }
                Ok(Ok(None)) => return Ok(Next::Closed),
                Ok(Err(e)) if self.alive => {
                    tracing::debug!("Exchange notification stream dropped: {e}");
                    return Ok(Next::Closed);
                }
                Ok(Err(e)) => return Err(AppError::upstream(format!("Exchange notifications: {e}"))),
            }
        }
    }
}

/// Consumes the complete envelopes in the buffer and says what they amount to.
fn take(buf: &mut Vec<u8>) -> AppResult<Option<Next>> {
    const END: &[u8] = b"Envelope>";
    let mut upto = 0;
    let mut i = 0;
    while let Some(p) = buf[i..].windows(END.len()).position(|w| w == END) {
        i += p + END.len();
        upto = i;
    }
    if upto == 0 {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&buf[..upto]).into_owned();
    buf.drain(..upto);
    if text.contains(r#"ResponseClass="Error""#) {
        return Err(AppError::upstream("Exchange ended the notification subscription"));
    }
    if EVENTS.iter().any(|e| text.contains(&format!("{e}>"))) {
        return Ok(Some(Next::Changed));
    }
    Ok(text.contains("ConnectionStatus>Closed").then_some(Next::Closed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelopes_split_across_chunks() {
        let mut b = b"<s:Envelope><t:NewMailEvent></t:NewMail".to_vec();
        assert!(take(&mut b).unwrap().is_none());
        b.extend_from_slice(b"Event></s:Envelope><s:Enve");
        assert!(matches!(take(&mut b).unwrap(), Some(Next::Changed)));
        assert_eq!(b, b"<s:Enve");
        let mut quiet = b"<Envelope><StatusEvent></StatusEvent></Envelope>".to_vec();
        assert!(take(&mut quiet).unwrap().is_none() && quiet.is_empty());
        let mut end = b"<Envelope><m:ConnectionStatus>Closed</m:ConnectionStatus></Envelope>".to_vec();
        assert!(matches!(take(&mut end).unwrap(), Some(Next::Closed)));
        assert!(take(&mut br#"<Envelope><X ResponseClass="Error"/></Envelope>"#.to_vec()).is_err());
    }
}
