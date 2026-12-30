//! Tolerant settings-only values. Network/provider protocol parsing stays strict.
use focusview_cloud::{AccessMode, Provider};
use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};
#[derive(Deserialize)]
#[serde(untagged)]
enum Known<T> {
    Value(T),
    Other(IgnoredAny),
}
pub fn sort<'de, D: Deserializer<'de>>(d: D) -> Result<crate::browser::SortField, D::Error> {
    Ok(match Known::deserialize(d)? {
        Known::Value(v) => v,
        Known::Other(_) => crate::browser::SortField::Name,
    })
}
pub fn provider<'de, D: Deserializer<'de>>(d: D) -> Result<Provider, D::Error> {
    Ok(match Known::deserialize(d)? {
        Known::Value(v) => v,
        Known::Other(_) => Provider::OpenAI,
    })
}
pub fn access<'de, D: Deserializer<'de>>(d: D) -> Result<AccessMode, D::Error> {
    Ok(match Known::deserialize(d)? {
        Known::Value(v) => v,
        Known::Other(_) => AccessMode::AskForApproval,
    })
}
pub fn skill<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<crate::agent_ui::settings::Skill, D::Error> {
    Ok(match Known::deserialize(d)? {
        Known::Value(v) => v,
        Known::Other(_) => crate::agent_ui::settings::Skill::Chat,
    })
}
pub fn models<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<Provider, crate::agent_ui::settings::Models>, D::Error> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Fields {
        chat: String,
        image: String,
    }
    struct ReadModels;
    impl<'de> Visitor<'de> for ReadModels {
        type Value = BTreeMap<Provider, crate::agent_ui::settings::Models>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("provider model settings")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(BTreeMap::new())
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(BTreeMap::new())
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some(key) = map.next_key::<Known<Provider>>()? {
                match key {
                    Known::Value(provider) => {
                        if let Known::Value(fields) = map.next_value::<Known<Fields>>()? {
                            result.insert(
                                provider,
                                crate::agent_ui::settings::Models {
                                    chat: fields.chat,
                                    image: fields.image,
                                },
                            );
                        }
                    }
                    Known::Other(_) => {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
            }
            Ok(result)
        }
    }
    d.deserialize_any(ReadModels)
}
