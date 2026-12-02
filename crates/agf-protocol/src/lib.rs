//! Wire DTOs for server event replay. The full schema is retained in schemas/.
pub mod sse;
pub mod wire;
use anyhow::Result;
use serde::Deserialize;
use serde_json::Value;
pub const WIRE: &str = "agf/0.1";
pub const MAX_COUNTER: u64 = (1u64 << 53) - 1;
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Live,
    Replay,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvelopeFields {
    pub protocol: String,
    pub session_id: String,
    pub epoch: String,
    pub seq: u64,
    pub delivery: Delivery,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: Value,
}
/// Construction validates the wire schema; payloads cannot change between decode and commit.
#[derive(Debug)]
pub struct Envelope(EnvelopeFields);
impl std::ops::Deref for Envelope {
    type Target = EnvelopeFields;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<'de> Deserialize<'de> for Envelope {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        wire::validate(&value).map_err(serde::de::Error::custom)?;
        let mut take_string = |key: &str| -> std::result::Result<String, D::Error> {
            match value[key].take() {
                Value::String(s) => Ok(s),
                _ => Err(serde::de::Error::custom(format!(
                    "expected server envelope field {key}"
                ))),
            }
        };
        let protocol = take_string("protocol")?;
        let session_id = take_string("session_id")?;
        let epoch = take_string("epoch")?;
        let kind = take_string("type")?;
        let delivery = match take_string("delivery")?.as_str() {
            "live" => Delivery::Live,
            "replay" => Delivery::Replay,
            _ => return Err(serde::de::Error::custom("invalid delivery")),
        };
        Ok(Self(EnvelopeFields {
            protocol,
            session_id,
            epoch,
            kind,
            delivery,
            seq: value["seq"]
                .as_u64()
                .ok_or_else(|| serde::de::Error::custom("missing server seq"))?,
            payload: value["payload"].take(),
        }))
    }
}
impl Envelope {
    pub fn decode(line: &str) -> Result<Self> {
        Ok(serde_json::from_str(line)?)
    }
    pub fn into_fields(self) -> EnvelopeFields {
        self.0
    }
    pub fn mark_replay(&mut self) {
        self.0.delivery = Delivery::Replay;
    }
    pub fn resequence(&mut self, seq: u64) -> Result<()> {
        anyhow::ensure!((1..=MAX_COUNTER).contains(&seq), "invalid sequence");
        self.0.seq = seq;
        Ok(())
    }
}
pub fn count(v: &Value) -> Result<u64> {
    v.as_u64()
        .filter(|v| *v <= MAX_COUNTER)
        .ok_or_else(|| anyhow::anyhow!("invalid integer counter"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unsafe_and_fractional_wire_counters() {
        for line in [
            include_str!("../../../examples/invalid/counter-float-lexeme.json"),
            include_str!("../../../examples/invalid/unsafe-counter.json"),
            include_str!("../../../examples/invalid/after-revision-float.json"),
        ] {
            assert!(Envelope::decode(line).is_err());
        }
    }
}
