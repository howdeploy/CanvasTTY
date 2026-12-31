use crate::workspace::APPS;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Launch {
    pub fields: Vec<Field>,
    pub applies_to: Option<Vec<String>>,
    #[serde(default)]
    pub policy: bool,
    #[serde(default, rename = "delegable")]
    pub _delegable: bool,
}
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub default: Option<Value>,
    pub options: Option<Vec<Choice>>,
    pub options_from: Option<String>,
    pub max_length: Option<usize>,
}
#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Boolean,
    Select,
    Text,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

fn valid(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.encode_utf16().count() <= limit
        && !text.chars().any(char::is_control)
}

impl Launch {
    pub fn read(data: &Value) -> Result<Self, String> {
        let launch: Self = serde_json::from_value(data.clone()).map_err(|e| e.to_string())?;
        if let Some(apps) = &launch.applies_to
            && (apps.is_empty()
                || apps.iter().any(|name| {
                    !crate::agents::KINDS
                        .iter()
                        .any(|&i| APPS[i].to_ascii_lowercase() == *name)
                }))
        {
            return Err("Invalid launch provider".into());
        }
        let mut keys = HashSet::new();
        if launch.fields.len() > 8
            || launch
                .fields
                .iter()
                .any(|f| !keys.insert(&f.key) || !f.valid())
        {
            return Err("Invalid plugin launch fields".into());
        }
        Ok(launch)
    }
    pub fn applies(&self, provider: &str) -> bool {
        self.applies_to
            .as_ref()
            .is_none_or(|apps| apps.iter().any(|a| a == provider))
    }
    #[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn normalize(&self, input: &Value) -> Result<Value, String> {
        let entries = input.as_object().ok_or("Expected plugin launch options")?;
        if entries
            .keys()
            .any(|k| !self.fields.iter().any(|f| f.key == *k))
        {
            return Err("Unknown plugin launch option".into());
        }
        let mut result = serde_json::json!({});
        for field in &self.fields {
            let value = entries
                .get(&field.key)
                .cloned()
                .unwrap_or_else(|| field.initial());
            if !field.accepts(&value, true) {
                return Err(format!("Invalid launch option {}", field.label));
            }
            result[&field.key] = value;
        }
        if serde_json::to_vec(&result).map_or(true, |v| v.len() > 4096) {
            return Err("Plugin options exceed 4 KiB".into());
        }
        Ok(result)
    }
}
impl Field {
    fn valid(&self) -> bool {
        let key = &self.key;
        if !valid(&self.label, 80)
            || key.len() > 40
            || !key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return false;
        }
        if self.options_from.is_some()
            && (self.kind != Kind::Select || self.options_from.as_deref() != Some("service"))
        {
            return false;
        }
        if let Some(n) = self.max_length
            && (self.kind != Kind::Text || !(1..=200).contains(&n))
        {
            return false;
        }
        if self.kind == Kind::Select {
            let Some(options) = &self.options else {
                return false;
            };
            let mut unique = HashSet::new();
            if !(1..=16).contains(&options.len())
                || !options
                    .iter()
                    .all(|o| valid(&o.value, 200) && valid(&o.label, 80) && unique.insert(&o.value))
            {
                return false;
            }
        } else if self.options.is_some() {
            return false;
        }
        self.default.as_ref().is_none_or(|v| self.accepts(v, false))
    }
    #[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
    pub fn initial(&self) -> Value {
        self.default.clone().unwrap_or_else(|| match self.kind {
            Kind::Text => Value::String(String::new()),
            Kind::Boolean => Value::Bool(false),
            Kind::Select => Value::String(self.options.as_ref().unwrap()[0].value.clone()),
        })
    }
    fn accepts(&self, value: &Value, dynamic: bool) -> bool {
        match self.kind {
            Kind::Boolean => value.is_boolean(),
            Kind::Text => value.as_str().is_some_and(|s| {
                s.encode_utf16().count() <= self.max_length.unwrap_or(200)
                    && !s.chars().any(char::is_control)
            }),
            Kind::Select => value.as_str().is_some_and(|s| {
                self.options
                    .as_ref()
                    .is_some_and(|choices| choices.iter().any(|o| o.value == s))
                    || dynamic && self.options_from.is_some() && valid(s, 200)
            }),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn declared_fields_defaults_dynamic_choices_and_bounds() {
        let spec = json!({"appliesTo":["claude"],"fields":[{"key":"opt","kind":"boolean","label":"Enable","default":true},{"key":"mode","kind":"select","label":"Mode","optionsFrom":"service","options":[{"value":"safe","label":"Safe"}]},{"key":"text","kind":"text","label":"Text","maxLength":3}]});
        let parsed = Launch::read(&spec).unwrap();
        assert!(parsed.applies("claude") && !parsed.applies("codex"));
        assert_eq!(
            parsed.normalize(&json!({})).unwrap(),
            json!({"opt":true,"mode":"safe","text":""})
        );
        assert!(
            parsed
                .normalize(&json!({"mode":"work","text":"a😀"}))
                .is_ok()
        );
        for bad in [
            json!({"text":"😀😀"}),
            json!({"opt":0}),
            json!({"mode":"a\nb"}),
            json!({"other":true}),
        ] {
            assert!(parsed.normalize(&bad).is_err());
        }
        for change in [
            json!({"kind":"other"}),
            json!({"key":"0test"}),
            json!({"key":"text"}),
            json!({"maxLength":201}),
            json!({"extra":true}),
            json!({"default":1}),
        ] {
            let mut bad = spec.clone();
            bad["fields"][0]
                .as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            assert!(Launch::read(&bad).is_err());
        }
    }
}
