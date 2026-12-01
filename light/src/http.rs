// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 EON contributors
//
// Additional permission under GNU GPL version 3 section 7:
// see LICENSE-EXCEPTION.md (EON Module ABI Exception 1.0).

//! The HTTP client addons are reached through: `ureq`, blocking, one agent.
//!
//! The same client as the command line's (`cli/src/main.rs`), for the same
//! reasons: a non-success status is a response, not a failure, and an error
//! never carries the URL, because an addon's address can hold a credential.

use std::io::Read as _;
use std::time::Duration;

use eon_stream_core::{HttpClient, HttpResponse, Limits};

pub struct Http {
    agent: ureq::Agent,
    limits: Limits,
}

impl Http {
    pub fn new() -> Self {
        let limits = Limits::default();
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(limits.timeout_ms))
            .redirects(u32::from(limits.max_redirects))
            .user_agent(concat!(
                "EON-Stream-Light/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/EON-Extensible-Open-Network)"
            ))
            .build();
        Self { agent, limits }
    }
}

impl HttpClient for Http {
    fn get(&self, url: &str) -> Result<HttpResponse, eon_stream_core::http::HttpError> {
        let response = match self.agent.get(url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let mut body = Vec::new();
                let _ = response.into_reader().read_to_end(&mut body);
                return Ok(HttpResponse { status, body });
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(eon_stream_core::http::HttpError::new(
                    t.message()
                        .map_or_else(|| t.kind().to_string(), ToOwned::to_owned),
                ));
            }
        };
        let status = response.status();
        let mut body = Vec::new();
        let cap = self.limits.max_body_bytes as u64 + 1;
        response
            .into_reader()
            .take(cap)
            .read_to_end(&mut body)
            .map_err(|e| eon_stream_core::http::HttpError::new(e.to_string()))?;
        Ok(HttpResponse { status, body })
    }

    fn limits(&self) -> Limits {
        self.limits
    }
}
