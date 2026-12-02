//! The values an adapter accepts as settings and the description it publishes
//! so the interface can edit them.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// One setting value a manager reports or accepts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConfigValue {
    /// A single line of text.
    String(String),
    /// A yes or no switch.
    Bool(bool),
    /// A whole number.
    Integer(i64),
    /// A list of independent text entries, such as paths.
    StringList(Vec<String>),
}

/// One editable setting in a manager's configuration schema.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ConfigField {
    /// The key the setting is stored under.
    pub key: String,
    /// The short name shown next to the control.
    pub label: String,
    /// A longer explanation of the setting, when the manager gives one.
    #[serde(default)]
    pub description: Option<String>,
    /// The kind of control used to edit the setting.
    pub field_type: ConfigFieldType,
    /// The value used when the setting has never been written.
    #[serde(default)]
    pub default: Option<ConfigValue>,
    /// The group the setting belongs to, when the manager groups settings.
    #[serde(default)]
    pub section: Option<String>,
    /// Whether Aeris owns this setting rather than the manager alone.
    #[serde(default)]
    pub aeris_managed: bool,
}

/// The control used to show and edit a configuration field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum ConfigFieldType {
    /// A free text box. This is the default when no type is named.
    #[default]
    Text,
    /// An on or off switch.
    Toggle,
    /// A numeric entry.
    Number,
    /// A choice among named alternatives.
    Select(Vec<String>),
    /// A list of file system paths.
    PathList,
    /// A single executable file chosen from the file system.
    ExecutablePath,
}

/// The full set of editable settings one manager advertises.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigSchema {
    /// The identifier of the manager that owns the settings.
    pub adapter_id: String,
    /// The settings, in the order the manager listed them.
    pub fields: Vec<ConfigField>,
}

/// The settings currently stored for one manager.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AdapterConfig {
    /// Setting values keyed by the field key they belong to.
    pub values: HashMap<String, ConfigValue>,
}

#[cfg(test)]
mod tests {
    //! Checks that the persisted setting shapes survive JSON unchanged.

    use super::{AdapterConfig, ConfigField, ConfigFieldType, ConfigSchema, ConfigValue};

    /// Round-trips a value through JSON and returns the decoded copy.
    fn round_trip_value(value: &ConfigValue) -> ConfigValue {
        let json = serde_json::to_string(value).expect("value serializes");
        serde_json::from_str(&json).expect("value deserializes")
    }

    /// Every value kind keeps its data through a JSON round trip.
    #[test]
    fn every_config_value_survives_a_json_round_trip() {
        let values = [
            ConfigValue::String("some/path".to_string()),
            ConfigValue::Bool(true),
            ConfigValue::Integer(-42),
            ConfigValue::StringList(vec!["one".into(), "two".into()]),
        ];

        for value in &values {
            assert_eq!(&round_trip_value(value), value);
        }

        assert_eq!(
            serde_json::to_string(&ConfigValue::String("x".into())).expect("string serializes"),
            r#"{"String":"x"}"#
        );
        assert_eq!(
            serde_json::to_string(&ConfigValue::Bool(false)).expect("bool serializes"),
            r#"{"Bool":false}"#
        );
        assert_eq!(
            serde_json::to_string(&ConfigValue::Integer(7)).expect("integer serializes"),
            r#"{"Integer":7}"#
        );
        assert_eq!(
            serde_json::to_string(&ConfigValue::StringList(vec!["a".into()]))
                .expect("list serializes"),
            r#"{"StringList":["a"]}"#
        );
    }

    /// All six field kinds keep their variant and payload through JSON.
    #[test]
    fn every_config_field_type_survives_a_json_round_trip() {
        let types = [
            ConfigFieldType::Text,
            ConfigFieldType::Toggle,
            ConfigFieldType::Number,
            ConfigFieldType::Select(vec!["first".into(), "second".into()]),
            ConfigFieldType::PathList,
            ConfigFieldType::ExecutablePath,
        ];

        for field_type in &types {
            let json = serde_json::to_string(field_type).expect("field type serializes");
            let decoded: ConfigFieldType =
                serde_json::from_str(&json).expect("field type deserializes");
            assert_eq!(
                json,
                serde_json::to_string(&decoded).expect("decoded field type serializes")
            );
        }

        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#""Text""#).expect("Text deserializes"),
            ConfigFieldType::Text
        ));
        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#""Toggle""#).expect("Toggle deserializes"),
            ConfigFieldType::Toggle
        ));
        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#""Number""#).expect("Number deserializes"),
            ConfigFieldType::Number
        ));
        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#"{"Select":["a","b"]}"#)
                .expect("Select deserializes"),
            ConfigFieldType::Select(ref choices) if choices == &["a", "b"]
        ));
        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#""PathList""#)
                .expect("PathList deserializes"),
            ConfigFieldType::PathList
        ));
        assert!(matches!(
            serde_json::from_str::<ConfigFieldType>(r#""ExecutablePath""#)
                .expect("ExecutablePath deserializes"),
            ConfigFieldType::ExecutablePath
        ));
    }

    /// The ownership flag and the optional fields survive a field round trip.
    #[test]
    fn aeris_managed_round_trips_with_the_other_field_data() {
        for managed in [true, false] {
            let field = ConfigField {
                key: "cache_dir".into(),
                label: "Cache directory".into(),
                description: Some("Where downloads are kept".into()),
                field_type: ConfigFieldType::PathList,
                default: Some(ConfigValue::StringList(vec!["/tmp/cache".into()])),
                section: Some("Storage".into()),
                aeris_managed: managed,
            };

            let json = serde_json::to_string(&field).expect("field serializes");
            let decoded: ConfigField = serde_json::from_str(&json).expect("field deserializes");

            assert_eq!(decoded.aeris_managed, managed);
            assert_eq!(decoded.key, "cache_dir");
            assert_eq!(decoded.label, "Cache directory");
            assert_eq!(
                decoded.description.as_deref(),
                Some("Where downloads are kept")
            );
            assert_eq!(decoded.section.as_deref(), Some("Storage"));
            assert_eq!(
                decoded.default,
                Some(ConfigValue::StringList(vec!["/tmp/cache".into()]))
            );
            assert_eq!(
                json,
                serde_json::to_string(&decoded).expect("decoded field serializes")
            );
        }

        let omitted: ConfigField =
            serde_json::from_str(r#"{"key":"k","label":"K","field_type":"Text"}"#)
                .expect("minimal field deserializes");
        assert!(!omitted.aeris_managed);
        assert!(omitted.description.is_none());
        assert!(omitted.default.is_none());
        assert!(omitted.section.is_none());
    }

    /// Schemas and stored adapter values also survive a JSON round trip.
    #[test]
    fn schemas_and_adapter_values_survive_a_json_round_trip() {
        let schema = ConfigSchema {
            adapter_id: "soar".into(),
            fields: vec![ConfigField {
                key: "threads".into(),
                label: "Threads".into(),
                description: None,
                field_type: ConfigFieldType::Number,
                default: Some(ConfigValue::Integer(4)),
                section: None,
                aeris_managed: false,
            }],
        };
        let schema_json = serde_json::to_string(&schema).expect("schema serializes");
        let decoded_schema: ConfigSchema =
            serde_json::from_str(&schema_json).expect("schema deserializes");
        assert_eq!(decoded_schema.adapter_id, "soar");
        assert_eq!(decoded_schema.fields.len(), 1);

        let mut config = AdapterConfig::default();
        config
            .values
            .insert("threads".into(), ConfigValue::Integer(4));
        let config_json = serde_json::to_string(&config).expect("config serializes");
        let decoded_config: AdapterConfig =
            serde_json::from_str(&config_json).expect("config deserializes");
        assert_eq!(decoded_config, config);
    }
}
