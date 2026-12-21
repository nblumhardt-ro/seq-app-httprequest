mod diagnostics;
mod http;
mod settings;
mod template;

use std::{io, panic, process::ExitCode};

use crate::{diagnostics::emit, http::Headers, settings::Settings};

/// The most of a failed response's body that's included in extended error diagnostics.
const RESPONSE_BODY_LIMIT: usize = 64 * 1024;

fn main() -> ExitCode {
    // Panics abort, so this is the only chance to report them
    panic::set_hook(Box::new(|panic| {
        emit(
            "Fatal",
            "The HTTP app panicked: {Panic}",
            [("Panic", panic.to_string().into())],
        );
    }));

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            emit(
                "Fatal",
                "The HTTP app could not run: {Error}",
                [("Error", error.into())],
            );
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let settings = Settings::from_env()?;

    let content_type = settings
        .body
        .as_ref()
        .map(|body| ("Content-Type".to_string(), body.content_type.clone()));
    let headers = Headers::new(settings.headers.iter().cloned().chain(content_type))
        .map_err(|error| error.to_string())?;

    // Seq writes one JSON-encoded event per line
    for event in io::stdin().lines() {
        let event = event.map_err(|error| error.to_string())?;
        if !event.trim().is_empty() {
            send(&settings, &headers, &event);
        }
    }

    Ok(())
}

fn send(settings: &Settings, headers: &Headers, event: &str) {
    let url = settings.url.render(event);
    let body = settings
        .body
        .as_ref()
        .map(|body| body.content.render(event));

    let mut properties = Vec::new();
    let message_template = match http::send(
        &settings.method,
        &url,
        headers,
        body.as_deref().map(str::as_bytes),
    ) {
        Ok(response) if response.is_success() => return,
        Ok(response) => {
            properties.push(("StatusCode", response.status().into()));
            if settings.extended_error_diagnostics {
                properties.push((
                    "ResponseBody",
                    response.into_text(RESPONSE_BODY_LIMIT).into(),
                ));
            }
            "Outbound HTTP request failed with status code {StatusCode}"
        }
        Err(error) => {
            properties.push(("Error", error.to_string().into()));
            "Outbound HTTP request failed: {Error}"
        }
    };

    if settings.extended_error_diagnostics {
        properties.push(("RequestUrl", url.into()));
    }

    emit("Error", message_template, properties);
}
