use super::*;
use crate::desktop::updates::{Download, Target, Update, download};
use gpui_kit::base::async_util::unbounded;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Policy {
    pub automatic: bool,
    pub skipped: Option<u64>,
    pub later: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            automatic: true,
            skipped: None,
            later: 0,
        }
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn version_key(version: &semver::Version) -> u64 {
    // A stable local preference key, never used to authenticate a release.
    version
        .to_string()
        .bytes()
        .fold(0xcbf29ce484222325, |n, b| {
            (n ^ b as u64).wrapping_mul(0x100000001b3)
        })
}
impl Policy {
    fn visible(self, version: &semver::Version, at: u64) -> bool {
        self.skipped != Some(version_key(version)) && at >= self.later
    }
}

#[derive(Default)]
pub(super) struct Updates {
    checking: bool,
    prompting: bool,
    available: Option<Update>,
    transfer: Option<Task<()>>,
}

#[derive(Clone)]
enum Choice {
    Package(Download),
    Notes(String),
}

// Dropping the GPUI task on cancel or window close must also stop the I/O.
struct StopOnDrop(tokio::task::AbortHandle);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Workbench {
    pub(super) fn show_update_control(&self) -> bool {
        self.updates.transfer.is_some()
            || self
                .updates
                .available
                .as_ref()
                .is_some_and(|u| self.preferences.updates.visible(&u.version, now()))
    }

    fn cancel_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.transfer.take().is_some() {
            window.show_toast(ToastMessage::info("Update download canceled."), cx);
            cx.notify();
        }
    }

    fn download_update(&mut self, file: Download, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.transfer.is_some() || self.quit_in_progress {
            return;
        }
        let Some(runtime) = crate::desktop::live_catalog::runtime() else {
            window.show_toast(
                ToastMessage::error(
                    "Could not start the download. Open Releases in Settings → Updates.",
                ),
                cx,
            );
            return;
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save update here".into()),
        });
        self.updates.transfer = Some(cx.spawn_in(window, async move |view, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    let job = runtime.spawn(download::save(file, paths.into_iter().next().unwrap()));
                    let _stop = StopOnDrop(job.abort_handle());
                    job.await.unwrap_or(Err("Update download failed. Open Releases in Settings → Updates.")).map(Some)
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err("Couldn't open the folder picker. Open Releases in Settings → Updates."),
            };
            let _ = view.update_in(cx, |view, w, cx| {
                view.updates.transfer = None;
                match result {
                    Ok(Some(path)) => {
                        cx.reveal_path(&path);
                        w.show_toast(ToastMessage::success("Download verified. Save your work and quit DataStudio before installing."), cx);
                    }
                    Ok(None) => {}
                    Err(message) => w.show_toast(ToastMessage::error(message),cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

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
                        if view.preferences.updates.automatic {
                            view.check_for_updates(false, window, cx)
                        }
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
        compact: bool,
        keyboard: bool,
        owner: WeakEntity<Self>,
    ) -> AnyElement {
        if self.updates.transfer.is_some() {
            let stop = if compact {
                icon_button(
                    "cancel-download",
                    IconName::Square,
                    "Cancel update download",
                )
            } else {
                Button::new("cancel-download")
                    .outline()
                    .label("Downloading…")
                    .icon(IconName::Square)
                    .h(px(25.))
            };
            return hover_hint(
                stop.focus_ring(keyboard).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |v, cx| v.cancel_download(w, cx));
                }),
                "Cancel update download",
                None,
            )
            .into_any_element();
        }
        let busy = self.updates.checking || self.updates.prompting;
        let Some(update) = self
            .updates
            .available
            .as_ref()
            .filter(|u| self.preferences.updates.visible(&u.version, now()))
        else {
            let label = if busy {
                "Checking for updates…"
            } else {
                "Check for updates"
            };
            return hover_hint(
                icon_button("application-updates", IconName::CircleArrowDown, label)
                    .ghost()
                    .focus_ring(keyboard)
                    .disabled(busy)
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |v, cx| v.check_for_updates(true, w, cx));
                    }),
                label,
                None,
            )
            .into_any_element();
        };
        let version = update.version.clone();
        let notes = update.notes_url.clone();
        let button = if compact {
            icon_button(
                "application-updates",
                IconName::CircleArrowDown,
                "Update DataStudio",
            )
        } else {
            Button::new("application-updates")
                .outline()
                .rounded_full()
                .label("Update DataStudio")
                .bg(gpui_kit::transparent_black())
                .border_color(rgb(0x548af7))
                .text_color(rgb(0x639aff))
                .text_size(px(13.25))
                .px(px(14.))
                .h(px(25.))
        };
        button
            .focus_ring(keyboard)
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let open = owner.clone();
                let options = owner.clone();
                let later = owner.clone();
                let link = notes.clone();
                let label = format!("{} → {}", env!("CARGO_PKG_VERSION"), version);
                let skip_version = version.clone();
                menu.accessibility_label("Update DataStudio")
                    .min_w(px(243.))
                    .item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .flex()
                                .items_start()
                                .gap(px(7.))
                                .h(px(48.))
                                .py(px(4.))
                                .child(
                                    Icon::new(IconName::CircleArrowDown)
                                        .size(px(16.))
                                        .text_color(cx.theme().link),
                                )
                                .child(
                                    pane().text_size(px(13.25)).child("Download Update").child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(label.clone()),
                                    ),
                                )
                        })
                        .accessibility_label("Download Update")
                        .on_click(move |_, w, cx| {
                            let _ = open.update(cx, |v, cx| v.show_update(w, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("What’s New…")
                            .on_click(move |_, _, cx| cx.open_url(&link)),
                    )
                    .submenu("Options", window, cx, move |menu, _, _| {
                        let skip = options.clone();
                        let options = options.clone();
                        let key = version_key(&skip_version);
                        menu.item(PopupMenuItem::new("Skip This Update").on_click(
                            move |_, w, cx| {
                                let _ = skip.update(cx, |v, cx| {
                                    v.preferences.updates.skipped = Some(key);
                                    v.persist_session(w, cx);
                                    cx.notify();
                                });
                            },
                        ))
                        .separator()
                        .item(
                            PopupMenuItem::new("Configure Updates…").on_click(move |_, w, cx| {
                                if let Some(owner) = options.upgrade() {
                                    workspace_controls::settings::open_updates(owner, w, cx);
                                }
                            }),
                        )
                    })
                    .item(
                        PopupMenuItem::new("Remind Me Later").on_click(move |_, w, cx| {
                            let _ = later.update(cx, |v, cx| {
                                v.preferences.updates.later = now().saturating_add(86400);
                                v.persist_session(w, cx);
                                cx.notify();
                            });
                        }),
                    )
            })
            .into_any_element()
    }

    pub(super) fn check_update_button(&self, owner: WeakEntity<Self>) -> Button {
        if self.updates.transfer.is_some() {
            return Button::new("settings-cancel-download")
                .label("Cancel Download")
                .outline()
                .h(px(28.))
                .on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |v, cx| v.cancel_download(w, cx));
                });
        }
        Button::new("settings-check-updates")
            .label("Check for Updates")
            .outline()
            .h(px(28.))
            .disabled(
                self.updates.checking || self.updates.prompting || Target::current().is_none(),
            )
            .on_click(move |_, w, cx| {
                let _ = owner.update(cx, |view, cx| view.check_for_updates(true, w, cx));
            })
    }

    pub(super) fn update_status(&self) -> String {
        if self.updates.transfer.is_some() {
            return "Downloading update…".into();
        }
        if self.updates.checking {
            return "Checking for updates…".into();
        }
        if let Some(u) = &self.updates.available {
            return format!("DataStudio {} is available", u.version);
        }
        format!("DataStudio {}", env!("CARGO_PKG_VERSION"))
    }

    fn check_for_updates(
        &mut self,
        show_result: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.updates.checking || self.updates.prompting || self.updates.transfer.is_some() {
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
                        if !show_result && !view.preferences.updates.automatic {
                            cx.notify();
                            return;
                        }
                        if !show_result && !view.quit_in_progress
                            && let Some(new) = &update
                            && view.preferences.updates.visible(&new.version, now())
                            && view.updates.available.as_ref().is_none_or(|last| last.version != new.version)
                        {
                            window.show_toast(ToastMessage::info(format!(
                                "DataStudio {} is available. Choose Update DataStudio in the toolbar when you're ready.", new.version
                            )), cx);
                        }
                        view.updates.available = update;
                        if show_result && view.updates.available.is_some() && !view.quit_in_progress
                        {
                            view.show_update(window, cx);
                        } else if show_result && view.updates.available.is_none() {
                            window.show_toast(
                                ToastMessage::info("No newer compatible release found."),
                                cx,
                            );
                        }
                    }
                    Ok(Err(error)) if show_result && error.downcast_ref::<reqwest::Error>().is_some_and(reqwest::Error::is_timeout) => {
                        window.show_toast(ToastMessage::error("Update check timed out. Retry or open Releases in Settings → Updates."), cx);
                    }
                    _ if show_result => {
                        window.show_toast(ToastMessage::error("Update check failed. Retry or open Releases in Settings → Updates."), cx);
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
        let description = if update.downloads.iter().all(|d| d.digest.is_some()) {
            "Choose a package and a folder. DataStudio checks the download against GitHub’s SHA-256 digest. Install it when you’re ready. See Notes for signing details."
        } else {
            "Choose a package to download. Packages without a GitHub digest open in your browser. Review signing details and checksums in Notes."
        };
        let title = format!("DataStudio {} is available", update.version);
        let links: Vec<_> = update
            .downloads
            .iter()
            .map(|download| {
                (
                    download.label,
                    Choice::Package(download.clone()),
                    cx.focus_handle(),
                )
            })
            .chain(std::iter::once((
                "Release notes",
                Choice::Notes(update.notes_url.clone()),
                cx.focus_handle(),
            )))
            .collect();
        let (send, answer) = unbounded();
        let later = cx.focus_handle();
        let initial_focus = later.clone();
        crate::desktop::dialog::open(window, cx, move |dialog, _, cx| {
            let keyboard_links = links.clone();
            let keyboard_send = send.clone();
            dialog
                .centered()
                .width(px(400.))
                .title(title.clone())
                .overlay_closable(false)
                .child(Label::new(description).text_color(cx.theme().muted_foreground))
                .on_ok(move |_, window, _| {
                    if let Some((_, url, _)) = keyboard_links
                        .iter()
                        .find(|(_, _, focus)| focus.is_focused(window))
                    {
                        let _ = keyboard_send.try_send(url.clone());
                    }
                    true
                })
                .footer(
                    crate::desktop::dialog::actions()
                        .child(
                            crate::desktop::dialog::action_button("update-later")
                                .label("Later")
                                .track_focus(&later)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .children(
                            links
                                .iter()
                                .enumerate()
                                .map(|(index, (label, url, focus))| {
                                    let send = send.clone();
                                    let url = url.clone();
                                    let short_label = match *label {
                                        "Release notes" => "Notes",
                                        "Download Ubuntu DEB" => "DEB",
                                        label => label.strip_prefix("Download ").unwrap_or(label),
                                    };
                                    crate::desktop::dialog::action_button(("update-link", index))
                                        .label(short_label)
                                        .accessibility_label(*label)
                                        .track_focus(focus)
                                        .on_click(move |_, window, cx| {
                                            let _ = send.try_send(url.clone());
                                            window.close_dialog(cx);
                                        })
                                }),
                        ),
                )
        });
        window.on_next_frame(move |window, cx| initial_focus.focus(window, cx));
        cx.spawn_in(window, async move |view, cx| {
            let answer = answer.recv().await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.updates.prompting = false;
                match answer {
                    Ok(Choice::Notes(url)) => cx.open_url(&url),
                    Ok(Choice::Package(file)) if file.digest.is_none() => cx.open_url(&file.url),
                    Ok(Choice::Package(file)) => view.download_update(file, window, cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Policy, version_key};
    #[test]
    fn reminders_expire_and_skip_only_one_release() {
        let release = semver::Version::parse("1.2.3-preview.4").unwrap();
        let newer = semver::Version::parse("1.2.3-preview.5").unwrap();
        let mut p = Policy {
            later: 900,
            ..Policy::default()
        };
        assert!(!p.visible(&release, 899));
        assert!(p.visible(&release, 900));
        p.skipped = Some(version_key(&release));
        assert!(!p.visible(&release, 999));
        assert!(p.visible(&newer, 999));
    }
}
