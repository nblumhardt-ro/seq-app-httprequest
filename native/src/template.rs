/// A stand-in for the Seq template language: rendering echoes the template source, with no
/// substitution or evaluation performed.
pub struct Template(String);

impl Template {
    /// A template with `{...}` holes to fill from event properties.
    pub fn parse(source: impl Into<String>) -> Self {
        Template(source.into())
    }

    /// Text to produce as-is.
    pub fn literal(text: impl Into<String>) -> Self {
        Template(text.into())
    }

    pub fn render(&self, _event: &str) -> String {
        self.0.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_echoed() {
        let event = r#"{"@t":"2026-01-01T00:00:00Z","Name":"world"}"#;
        assert_eq!(
            "Hello, {Name}!",
            Template::parse("Hello, {Name}!").render(event)
        );
        assert_eq!(
            r#"{"a":{}}"#,
            Template::literal(r#"{"a":{}}"#).render(event)
        );
    }
}
