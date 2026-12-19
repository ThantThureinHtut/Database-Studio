//! A test report is safe to display and copy. No addresses, credentials or driver text.
use super::{ConnectionEditor, Engine, TransportError};
use crate::desktop::{chrome::icon_button, live_catalog::Issue};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, Icon},
    *,
};
use std::time::Duration;

pub(super) enum ConnectionCheck {
    Running { _task: Task<()> },
    Finished(Result<(), Failure>, Duration),
    Canceled,
}

pub(super) struct Failure {
    stage: &'static str,
    reason: &'static str,
    hint: &'static str,
}

impl From<Issue> for Failure {
    fn from(issue: Issue) -> Self {
        use Issue::*;
        let (stage, hint) = match issue {
            InvalidFile | UnverifiedFile | FileChanged => (
                "SQLite file",
                "Select the original file again and check that your account can read it.",
            ),
            FileBusy => (
                "SQLite lock",
                "Check for an open transaction in another app.",
            ),
            InvalidCa | Tls => (
                "TLS verification",
                "Verify the certificate issuer and expiry date. Use the server name listed on the certificate.",
            ),
            MissingDatabase | DatabaseNotFound => (
                "Database name",
                "Confirm the name on the selected server, including capitalization.",
            ),
            DatabaseAccess | Permission => (
                "Database access",
                "Ask the administrator to confirm read access to the database and its catalog.",
            ),
            MissingUser | MissingPassword => (
                "Credentials",
                "Use the credentials for this database account.",
            ),
            UnsupportedTransport => (
                "Address",
                "Use the host and port supplied by the database administrator.",
            ),
            ConflictingDriverSettings => (
                "Driver settings",
                "Review the PostgreSQL environment variables set for this app.",
            ),
            Authentication => (
                "Sign-in",
                "Confirm the account is enabled and allowed to connect from this computer.",
            ),
            Dns => (
                "Name lookup",
                "Check the host spelling and whether the server requires an internal DNS service or VPN.",
            ),
            ConnectionRefused => (
                "TCP connection",
                "Check that the database service is running and listening on the selected port. Check the firewall rules for this computer.",
            ),
            Network => (
                "Network",
                "Check whether the server requires a VPN or a firewall rule for your network.",
            ),
            Unavailable => (
                "Connection",
                "Verify the selected engine and confirm that the database service is running.",
            ),
            Timeout => (
                "Timeout",
                "Check network access and server load before trying again.",
            ),
            Busy | Canceled => (
                "Test interrupted",
                "Run the test again when the database is ready.",
            ),
        };
        Self {
            stage,
            reason: issue.message(),
            hint,
        }
    }
}

impl From<TransportError> for Failure {
    fn from(issue: TransportError) -> Self {
        let hint = match issue {
            TransportError::SshHostKey => {
                "Confirm the fingerprint with the gateway administrator before trusting a changed key."
            }
            TransportError::Tcp => {
                "For a live server, verify that the database is running and listening on the configured port."
            }
            TransportError::CertificateTrust => {
                "For a live server, confirm the issuing authority and verify that the server presents the full certificate chain."
            }
            TransportError::Timeout => {
                "For a live server, check VPN access, firewall rules and server load."
            }
        };
        Self {
            stage: issue.label(),
            reason: issue.message(),
            hint,
        }
    }
}

impl ConnectionEditor {
    fn mode_summary(&self) -> &'static str {
        if !self.draft.live {
            "Demo uses sample data. No server connection is made."
        } else if self.draft.allows_live_creation() {
            "Review each table or view before creating it."
        } else {
            match self.draft.engine {
                Engine::Mongo => "Browse documents in read-only mode.",
                Engine::Redis if self.draft.allows_redis_key_scan() => "Search for keys by prefix.",
                Engine::Redis => "Open a known key by its exact name.",
                _ => "Browse data and run read-only SQL.",
            }
        }
    }

    pub(super) fn report(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let info = (IconName::Info, theme.muted_foreground);
        let error = (IconName::CircleX, theme.danger);
        let success = (IconName::CircleCheck, theme.success);
        let live = self.draft.live;
        let ((icon, ink), title, body, elapsed) = if self.folder_task.is_some() {
            (
                info,
                "Creating the workspace folder…".into(),
                String::new(),
                None,
            )
        } else if let Some(message) = self.folder_issue {
            (error, "Workspace folder".into(), message.to_owned(), None)
        } else if let Some(issue) = self.issue {
            (
                error,
                format!("Check {} · {}", issue.section.label(), issue.field.label()),
                issue.message.to_owned(),
                None,
            )
        } else {
            match &self.check {
                None => (info, self.mode_summary().into(), String::new(), None),
                Some(ConnectionCheck::Running { .. }) => (
                    info,
                    if live {
                        "Testing connection…"
                    } else {
                        "Simulating transport…"
                    }
                    .into(),
                    String::new(),
                    None,
                ),
                Some(ConnectionCheck::Canceled) => (
                    info,
                    "Test canceled. You can try again.".into(),
                    String::new(),
                    None,
                ),
                Some(ConnectionCheck::Finished(Ok(()), time)) => {
                    let detail = match (live, self.draft.engine) {
                        (false, _) => "The demo profile is valid. No server was contacted.",
                        (true, Engine::Sqlite) => {
                            "Opened the file read-only and verified access to the SQLite catalog."
                        }
                        (true, _) => {
                            "The server responded to the test. Choose Connect to open the workspace."
                        }
                    };
                    (
                        success,
                        if live {
                            "Connection successful"
                        } else {
                            "Demo settings passed"
                        }
                        .into(),
                        detail.into(),
                        Some(time),
                    )
                }
                Some(ConnectionCheck::Finished(Err(failure), time)) => {
                    let test = if live {
                        "Test failed"
                    } else {
                        "Demo test failed"
                    };
                    (
                        error,
                        format!("{test} · {}", failure.stage),
                        format!("{} {}", failure.reason, failure.hint),
                        Some(time),
                    )
                }
            }
        };
        let details = !body.is_empty();
        let meta = elapsed.map(|time| {
            let ms = time.as_millis();
            let duration = match ms {
                0 => "<1 ms".to_owned(),
                1..1000 => format!("{ms} ms"),
                _ => format!("{:.2} s", time.as_secs_f32()),
            };
            format!("{} · {duration}", self.draft.engine.name())
        });
        let full = [title.as_str(), meta.as_deref().unwrap_or(""), body.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        div()
            .id("connection-test-status")
            .role(if icon == IconName::CircleX {
                Role::Alert
            } else {
                Role::Status
            })
            .aria_label(full.clone())
            .track_focus(&self.status_focus)
            .tab_stop(details)
            .focus_visible(|row| row.underline())
            .flex()
            .items_start()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .child(Icon::new(icon).size(px(15.)).text_color(ink)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_h(px(92.))
                    .id("report-scroll")
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x_2()
                            .line_height(px(20.))
                            .text_size(px(if details { 13. } else { 12. }))
                            .text_color(if details { theme.foreground } else { ink })
                            .font_weight(if details {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(title)
                            .children(meta.map(|text| {
                                div()
                                    .ml_auto()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(theme.muted_foreground)
                                    .child(text)
                            })),
                    )
                    .children(details.then(|| {
                        div()
                            .mt(px(2.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(theme.foreground)
                            .child(body)
                    })),
            )
            .children(details.then(|| {
                icon_button("copy-test-details", IconName::Copy, "Copy test details")
                    .size(px(22.))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(full.clone()))
                    })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Failure, Issue, TransportError};

    #[test]
    fn tests_identify_the_failure_and_suggest_a_next_step() {
        for problem in TransportError::ALL {
            let failure = Failure::from(problem);
            assert_eq!(failure.stage, problem.label());
            assert_eq!(failure.reason, problem.message());
            assert!(!failure.hint.is_empty());
        }
        for (problem, step) in [
            (Issue::ConnectionRefused, "listening"),
            (Issue::Tls, "issuer"),
            (Issue::Authentication, "account"),
            (Issue::Dns, "VPN"),
            (Issue::Permission, "read access"),
        ] {
            let failure = Failure::from(problem);
            assert_eq!(failure.reason, problem.message());
            assert!(failure.hint.contains(step));
        }
    }
}
