//! The built-in Teams caption service's data-channel messages (data ID 3, JSON version 1.1).
//! Text is ephemeral and deliberately omitted from debug output.
use std::fmt;

use serde_json::Value;

use crate::mcp::Depacketizer;

/// One service recognition result. The speaker, audio timestamp and track identify its continuing utterance;
/// result IDs advance on each interim/final update.
#[derive(Clone, PartialEq, Eq)]
pub struct Caption {
    pub id: String,
    pub speaker: Option<String>,
    pub display_name: Option<String>,
    pub text: String,
    pub final_result: bool,
    pub spoken_language: String,
    pub track_language: String,
    pub audio_timestamp: u64,
    pub duration: u64,
}

impl fmt::Debug for Caption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Caption")
            .field("final_result", &self.final_result)
            .field("text_bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// The service's `LanguageMismatch` event: the language it heard differs from the call's spoken language. Both codes
/// are kept as the service sent them (lower case); a code the client does not know stays unknown to it.
#[derive(Clone, PartialEq, Eq)]
pub struct LanguageMismatch {
    pub speaker: Option<String>,
    /// The spoken language the service used when it heard the speech (a locale such as `en-us`).
    pub current: String,
    /// The language the service heard (a language code such as `de`).
    pub detected: String,
}

impl fmt::Debug for LanguageMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanguageMismatch")
            .field("current", &self.current)
            .field("detected", &self.detected)
            .finish_non_exhaustive()
    }
}

/// What one caption message carried.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub captions: Vec<Caption>,
    pub mismatches: Vec<LanguageMismatch>,
}

/// Reassembles caption packets; ignores other data IDs and unsupported/malformed messages.
#[derive(Default)]
pub(crate) struct Receiver {
    framing: Depacketizer,
    pending_bytes: usize,
}

impl Receiver {
    pub(crate) fn receive(&mut self, packet: &[u8]) -> Received {
        if packet.get(2).is_none_or(|id| id & 63 != 3) {
            return Received::default();
        }
        if packet.get(2).is_some_and(|flags| flags & 0x80 != 0) {
            self.pending_bytes = 0;
        }
        self.pending_bytes = self.pending_bytes.saturating_add(packet.len());
        if self.pending_bytes > 128 * 1024 {
            self.framing = Depacketizer::default();
            self.pending_bytes = 0;
            return Received::default();
        }
        let Ok(Some(message)) = self.framing.depacketize(packet) else {
            return Received::default();
        };
        self.pending_bytes = 0;
        read(&message.data)
    }
}

fn read(bytes: &[u8]) -> Received {
    if bytes.len() > 128 * 1024 {
        return Received::default();
    }
    let Ok(body) = serde_json::from_slice::<Value>(bytes) else {
        return Received::default();
    };
    if body.get("version").and_then(Value::as_str) != Some("1.1") {
        return Received::default();
    }
    Received {
        captions: captions(&body),
        mismatches: mismatches(&body),
    }
}

fn bounded(value: &Value, key: &str, max: usize) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .filter(|value| value.len() <= max)
        .map(str::to_owned)
}

fn mismatches(body: &Value) -> Vec<LanguageMismatch> {
    body.get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(32)
        .filter(|event| event.get("type").and_then(Value::as_str) == Some("LanguageMismatch"))
        .filter_map(|event| {
            let code = |key| {
                bounded(event, key, 16)
                    .filter(|code| !code.is_empty())
                    .map(|code| code.to_ascii_lowercase())
            };
            Some(LanguageMismatch {
                speaker: bounded(event, "userId", 256),
                current: code("currentLanguage")?,
                detected: code("detectedLanguage")?,
            })
        })
        .collect()
}

fn captions(body: &Value) -> Vec<Caption> {
    body.get("recognitionResults")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|result| {
            let bounded = |key: &str, max: usize| bounded(result, key, max);
            let id = bounded("id", 256).filter(|id| !id.is_empty())?;
            let text = bounded("text", 8192)?;
            Some(Caption {
                id,
                speaker: bounded("userId", 256),
                display_name: bounded("displayName", 256).filter(|name| !name.trim().is_empty()),
                text,
                final_result: result.get("isFinal")?.as_bool()?,
                spoken_language: bounded("spokenLanguage", 64).unwrap_or_default(),
                track_language: bounded("trackLanguage", 64).unwrap_or_default(),
                audio_timestamp: result
                    .get("timestampAudioSent")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                duration: result.get("duration").and_then(Value::as_u64).unwrap_or_default(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{MIXER_RECIPIENT, Packetizer};
    use serde_json::json;

    #[test]
    fn actual_framing_carries_interim_and_final_without_mcp_version_prefix() {
        let mut receiver = Receiver::default();
        let mut packets = Packetizer::new(3);
        for final_result in [false, true] {
            let body = json!({"version":"1.1","recognitionResults":[{
                "id":"synthetic/1","userId":"8:orgid:00000000-0000-4000-8000-00000000000a",
                "displayName":"Lab Speaker","text":"Synthetic caption.","isFinal":final_result,
                "spokenLanguage":"en-us","trackLanguage":"en-us","timestampAudioSent":123_456_789,"duration":3_000_000
            }]});
            let packet = packets.packetize(127, &[MIXER_RECIPIENT], body.to_string().as_bytes());
            let captions = receiver.receive(&packet).captions;
            assert_eq!(captions.len(), 1);
            assert_eq!(captions[0].final_result, final_result);
            assert_eq!(captions[0].text, "Synthetic caption.");
            assert!(!format!("{:?}", captions[0]).contains("Synthetic caption"));
        }
    }

    #[test]
    fn unsupported_and_malformed_payloads_are_ignored() {
        for body in [
            b"unreadable".as_slice(),
            br#"{"version":"2","recognitionResults":[]}"#,
            br#"{"version":"1.1","recognitionResults":[{"id":"x","text":"x","isFinal":"false"}]}"#,
        ] {
            assert_eq!(read(body), Received::default());
        }
        assert_eq!(read(&vec![b' '; 128 * 1024 + 1]), Received::default());
    }

    #[test]
    fn language_mismatch_events_are_read_and_other_events_are_ignored() {
        let body = json!({"version":"1.1","events":[
            {"type":"LanguageMismatch","id":"synthetic/9","userId":"8:orgid:00000000-0000-4000-8000-00000000000a",
             "currentLanguage":"en-US","detectedLanguage":"DE","timestamp":1},
            {"type":"SomethingElse","currentLanguage":"en-us","detectedLanguage":"fr"},
            {"type":"LanguageMismatch","currentLanguage":"en-us"},
            {"type":"LanguageMismatch","currentLanguage":"en-us","detectedLanguage":"a-code-much-too-long"}
        ]});
        let received = read(body.to_string().as_bytes());
        assert!(received.captions.is_empty());
        assert_eq!(
            received.mismatches,
            [LanguageMismatch {
                speaker: Some("8:orgid:00000000-0000-4000-8000-00000000000a".into()),
                current: "en-us".into(),
                detected: "de".into(),
            }]
        );
    }
}
