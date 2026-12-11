use super::*;
use crate::desktop::updates::{Target, Update};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Updates {
    checking: bool,
    prompting: bool,
    available: Option<Update>,
}

impl Workbench {
    pub(in crate::desktop) fn schedule_update_checks(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Isolated workspaces are also used by the package startup tests.
        if Target::current().is_none()
            || std::env::var_os("DATASTUDIO_SESSION_FILE").is_some()
            || std::env::var_os("DATASTUDIO_CHECK_UPDATES").is_some_and(|value| value == "0")
        {
            return;
        }
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |view, cx| {
            executor.timer(Duration::from_secs(5)).await;
            loop {
                if view
                    .update_in(cx, |view, window, cx| {
                        view.check_for_updates(false, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
                executor.timer(Duration::from_secs(6 * 60 * 60)).await;
            }
        })
        .detach();
    }

    pub(super) fn update_button(
        &self,
        narrow: bool,
        keyboard: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let label = if self.updates.available.is_some() {
            "Update available"
        } else if self.updates.checking || self.updates.prompting {
            "Checking for updates…"
        } else {
            "Check for updates"
        };
        let button = if self.updates.available.is_some() && !narrow {
            command("application-updates", IconName::Download, label)
        } else {
            icon_button("application-updates", IconName::Download, label)
        };
        hover_hint(
            button
                .ghost()
                .focus_ring(keyboard)
                .disabled(self.updates.checking || self.updates.prompting)
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.updates.available.is_some() {
                        view.show_update(window, cx);
                    } else {
                        view.check_for_updates(true, window, cx);
                    }
                })),
            label,
            None,
        )
    }

    fn check_for_updates(
        &mut self,
        show_result: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.updates.checking || self.updates.prompting {
            return;
        }
        let Some(target) = Target::current() else {
            return;
        };
        let Some(runtime) = crate::desktop::live_catalog::runtime() else {
            if show_result {
                window.show_toast(ToastMessage::error("Could not check for updates."), cx);
            }
            return;
        };
        self.updates.checking = true;
        cx.notify();

        let check = runtime.spawn(crate::desktop::updates::check(target));
        cx.spawn_in(window, async move |view, cx| {
            let result = check.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.updates.checking = false;
                match result {
                    Ok(Ok(update)) => {
                        let newly_available = update.as_ref().is_some_and(|now| {
                            view.updates
                                .available
                                .as_ref()
                                .is_none_or(|previous| now.version != previous.version)
                        });
                        view.updates.available = update;
                        if let Some(update) = &view.updates.available {
                            if show_result
                                || (newly_available
                                    && !view.quit_in_progress
                                    && window.is_window_active()
                                    && !window.has_active_dialog(cx))
                            {
                                view.show_update(window, cx);
                            } else if newly_available {
                                window.show_toast(
                                    ToastMessage::info(format!(
                                        "DataStudio {} is available. Choose Update available in the toolbar.",
                                        update.version
                                    )),
                                    cx,
                                );
                            }
                        } else if show_result {
                            window.show_toast(
                                ToastMessage::info("No newer compatible release found."),
                                cx,
                            );
                        }
                    }
                    _ if show_result => {
                        window.show_toast(
                            ToastMessage::error("Could not check for updates. Try again later."),
                            cx,
                        );
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.prompting {
            return;
        }
        let Some(update) = &self.updates.available else {
            return;
        };
        self.updates.prompting = true;
        let mut buttons = vec![PromptButton::Cancel("Later".into())];
        buttons.extend(
            update
                .downloads
                .iter()
                .map(|download| PromptButton::Ok(download.label.into())),
        );
        buttons.push(PromptButton::Ok("Release notes".into()));
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("DataStudio {} is available", update.version),
            Some("Open release notes to review signing status and checksums, or download a package from GitHub."),
            &buttons,
            cx,
        );
        let urls: Vec<_> = update
            .downloads
            .iter()
            .map(|download| download.url.clone())
            .chain(std::iter::once(update.notes_url.clone()))
            .collect();
        cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            let _ = view.update_in(cx, |view, _, cx| {
                view.updates.prompting = false;
                if let Ok(choice) = answer
                    && let Some(url) = choice.checked_sub(1).and_then(|index| urls.get(index))
                {
                    cx.open_url(url);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
