use std::env;

use crate::{http::Method, template::Template};

pub struct Settings {
    pub url: Template,
    pub method: Method,
    pub body: Option<Body>,
    pub headers: Vec<(String, String)>,
    pub extended_error_diagnostics: bool,
}

pub struct Body {
    pub content: Template,
    pub content_type: String,
}

impl Settings {
    pub fn from_env() -> Result<Self, String> {
        Self::read(|name| env::var(format!("SEQ_APP_SETTING_{name}")).ok())
    }

    /// Read settings by their upper-case names.
    fn read(setting: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let setting = |name| setting(name).filter(|value| !value.is_empty());
        let flag = |name| setting(name).is_some_and(|value| value.eq_ignore_ascii_case("true"));

        let url = setting("URL").ok_or("The `Url` setting is required.")?;

        let method = match setting("METHOD").as_deref() {
            Some("GET") => Method::Get,
            Some("PUT") => Method::Put,
            Some("POST") | None => Method::Post,
            Some("DELETE") => Method::Delete,
            Some("HEAD") => Method::Head,
            Some(other) => return Err(format!("The method `{other}` is not supported.")),
        };

        let media_type = setting("MEDIATYPE");
        let body = match (setting("BODY"), &media_type) {
            (None, None) => None,
            (body, _) => {
                let body = body.unwrap_or_default();
                Some(Body {
                    content: if flag("BODYISTEMPLATE") {
                        Template::parse(body)
                    } else {
                        Template::literal(body)
                    },
                    content_type: format!(
                        "{}; charset=utf-8",
                        media_type.as_deref().unwrap_or("text/plain")
                    ),
                })
            }
        };

        let mut headers = Vec::new();
        if let Some(header) =
            setting("AUTHENTICATIONHEADER").filter(|header| !header.trim().is_empty())
        {
            headers.push(parse_header(&header)?);
        }
        if let Some(other) = setting("OTHERHEADERS") {
            for line in other.lines().take_while(|line| !line.trim().is_empty()) {
                headers.push(parse_header(line)?);
            }
        }

        Ok(Settings {
            url: Template::parse(url),
            method,
            body,
            headers,
            extended_error_diagnostics: flag("EXTENDEDERRORDIAGNOSTICS"),
        })
    }
}

fn parse_header(header: &str) -> Result<(String, String), String> {
    match header.split_once(':') {
        Some((name, value)) if !name.is_empty() => Ok((name.trim().into(), value.trim().into())),
        _ => Err("The header must be specified in `Name: Value` format.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(settings: &[(&str, &str)]) -> Result<Settings, String> {
        Settings::read(|name| {
            settings
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn invalid_header_settings_are_not_parsed() {
        for header in ["", "Name", "Name Value", ":Value"] {
            assert!(parse_header(header).is_err(), "{header:?}");
        }
    }

    #[test]
    fn valid_header_settings_are_parsed() {
        for (header, name, value) in [
            ("Name: Value", "Name", "Value"),
            ("Name:Value", "Name", "Value"),
            ("Name: Value ", "Name", "Value"),
            ("Name:", "Name", ""),
            ("Dashed-Name: Value", "Dashed-Name", "Value"),
            ("Name: Value: Value", "Name", "Value: Value"),
        ] {
            assert_eq!(Ok((name.into(), value.into())), parse_header(header));
        }
    }

    #[test]
    fn url_is_required() {
        assert!(read(&[]).is_err());
        assert!(read(&[("URL", "")]).is_err());
    }

    #[test]
    fn method_defaults_to_post() {
        let method = |method| {
            read(&[("URL", "http://example.com"), ("METHOD", method)])
                .map(|settings| settings.method)
        };

        assert!(matches!(method(""), Ok(Method::Post)));
        assert!(matches!(method("HEAD"), Ok(Method::Head)));
        assert!(method("PATCH").is_err());
    }

    #[test]
    fn no_body_is_sent_unless_body_or_media_type_is_set() {
        assert!(
            read(&[("URL", "http://example.com")])
                .unwrap()
                .body
                .is_none()
        );

        let body = read(&[("URL", "http://example.com"), ("BODY", "{}")])
            .unwrap()
            .body
            .unwrap();
        assert_eq!("{}", body.content.render(""));
        assert_eq!("text/plain; charset=utf-8", body.content_type);

        let body = read(&[
            ("URL", "http://example.com"),
            ("MEDIATYPE", "application/json"),
        ])
        .unwrap()
        .body
        .unwrap();
        assert_eq!("", body.content.render(""));
        assert_eq!("application/json; charset=utf-8", body.content_type);
    }

    #[test]
    fn authentication_header_precedes_other_headers_which_end_at_a_blank_line() {
        let settings = read(&[
            ("URL", "http://example.com"),
            (
                "AUTHENTICATIONHEADER",
                "Authorization: Basic YWxhZGRpbjpvcGVuc2VzYW1l",
            ),
            ("OTHERHEADERS", "X-Test-A: a\r\nX-Test-B: b\n\nX-Test-C: c"),
        ])
        .unwrap();

        assert_eq!(
            vec![
                (
                    "Authorization".to_string(),
                    "Basic YWxhZGRpbjpvcGVuc2VzYW1l".to_string()
                ),
                ("X-Test-A".into(), "a".into()),
                ("X-Test-B".into(), "b".into()),
            ],
            settings.headers
        );
    }

    #[test]
    fn checkboxes_are_read_as_booleans() {
        assert!(
            !read(&[("URL", "http://example.com")])
                .unwrap()
                .extended_error_diagnostics
        );
        assert!(
            read(&[
                ("URL", "http://example.com"),
                ("EXTENDEDERRORDIAGNOSTICS", "True")
            ])
            .unwrap()
            .extended_error_diagnostics
        );
    }
}
