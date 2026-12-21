use std::{
    io::{self, Write},
    time::SystemTime,
};

use serde_json::{Map, Value};

/// Write a diagnostic event to `stderr` in CLEF, where Seq collects it.
pub fn emit(
    level: &str,
    message_template: &str,
    properties: impl IntoIterator<Item = (&'static str, Value)>,
) {
    let mut event = Map::new();
    event.insert(
        "@t".into(),
        humantime::format_rfc3339_micros(SystemTime::now())
            .to_string()
            .into(),
    );
    event.insert("@l".into(), level.into());
    event.insert("@mt".into(), message_template.into());
    event.extend(
        properties
            .into_iter()
            .map(|(name, value)| (name.into(), value)),
    );

    let _ = writeln!(io::stderr().lock(), "{}", Value::Object(event));
}
