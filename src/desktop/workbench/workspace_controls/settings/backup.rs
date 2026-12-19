use super::*;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    datastudio_settings: u8,
    preferences: Preferences,
}

fn write(path: &Path, p: Preferences) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(&Backup {
        datastudio_settings: 1,
        preferences: p,
    })?;
    let mut file = std::fs::File::create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()
}

fn read(path: PathBuf) -> Result<Vec<u8>, &'static str> {
    const MAX: u64 = 512 * 1024;
    let message = "Choose a readable JSON file up to 512 KB.";
    let meta = path.symlink_metadata().map_err(|_| message)?;
    if !meta.is_file()
        || meta.len() > MAX
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return Err(message);
    }
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(|_| message)?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| message)?;
    if bytes.len() as u64 > MAX {
        return Err(message);
    }
    Ok(bytes)
}
pub(super) fn load(state: &Entity<Settings>, theme: bool, w: &mut Window, cx: &mut App) {
    let select = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(
            if theme {
                "Import a theme JSON file"
            } else {
                "Import DataStudio settings"
            }
            .into(),
        ),
    });
    let weak = state.downgrade();
    w.spawn(cx, async move |cx| {
        let Ok(Ok(Some(paths))) = select.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let data = cx
            .background_executor()
            .spawn(async move { read(path) })
            .await;
        let _ = cx.update(|w, cx| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let result = data.and_then(|bytes| {
                state.update(cx, |s, cx| {
                    if theme {
                        let colors = plugins::parse(&bytes)?;
                        s.plugins.import(colors, &s.draft, cx);
                        s.fields[1].update(cx, |i, cx| i.set_value("", w, cx));
                    } else {
                        let backup: Backup = serde_json::from_slice(&bytes)
                            .map_err(|_| "Choose a DataStudio settings backup.")?;
                        if backup.datastudio_settings != 1 {
                            return Err("Unsupported backup version.");
                        }
                        let prefs = backup.preferences;
                        s.draft.update(cx, |d, cx| {
                            *d = prefs;
                            cx.notify();
                        });
                        s.grid.reset(prefs.grid, w, cx);
                        s.editor_fields.set_style(prefs.editor, w, cx);
                    }
                    cx.notify();
                    Ok(())
                })
            });
            match result {
                Ok(()) => w.show_toast(
                    ToastMessage::info("Imported into Settings. Choose Apply or OK to keep it."),
                    cx,
                ),
                Err(message) => w.show_toast(ToastMessage::error(message), cx),
            }
        });
    })
    .detach();
}
pub(super) fn page(owner: &Entity<Workbench>, state: &Entity<Settings>, cx: &App) -> Div {
    let p = owner.read(cx).preferences;
    let state = state.clone();
    section("Local backup",cx)
        .child("Save your applied preferences to a new JSON file. You can use the file on another computer. Connections, SQL files and API keys are excluded.")
        .child(div().flex().gap_2().flex_wrap()
            .child(Button::new("export-settings").outline().label("Export Settings…").on_click(move|_,w,cx|{
                let dir=std::env::home_dir().unwrap_or_else(||".".into());
                let picker=cx.prompt_for_new_path(&dir,Some("DataStudio-settings.json"));
                w.spawn(cx,async move|cx|{
                    let Ok(Ok(Some(path)))=picker.await else{return;};
                    let saved=cx.background_executor().spawn(async move{write(&path,p)}).await;
                    let _=cx.update(|w,cx|w.show_toast(if saved.is_ok(){ToastMessage::success("Settings backup saved.")}else{ToastMessage::error("Could not save the backup. Choose a new file name.")},cx));
                }).detach();
            }))
            .child(Button::new("import-settings").outline().label("Import Settings…").on_click(move|_,w,cx|load(&state,false,w,cx))))
        .child(div().text_color(cx.theme().muted_foreground).child("Import replaces the current preference draft. Cancel discards the import."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn previous_preferences_keep_existing_choices_and_default_new_fields() {
        let mut saved = serde_json::to_value(Preferences::default()).unwrap();
        let fields = saved.as_object_mut().unwrap();
        for name in [
            "packs",
            "pinned_page",
            "pin_docs",
            "pin_assistant",
            "grid",
            "updates",
        ] {
            fields.remove(name);
        }
        saved["pin_files"] = serde_json::json!(false);
        let restored = serde_json::from_value::<Preferences>(saved).unwrap();
        assert_eq!(
            restored,
            Preferences {
                pin_files: false,
                ..Preferences::default()
            }
        );
    }

    #[core::prelude::v1::test]
    fn backups_have_only_preferences_and_never_replace_an_existing_file() {
        let path = std::env::temp_dir().join(format!(
            "datastudio-settings-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let p = Preferences {
            pin_files: false,
            ..Preferences::default()
        };
        write(&path, p).unwrap();
        assert!(write(&path, Preferences::default()).is_err());
        let data = read(path.clone()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            serde_json::from_slice::<Backup>(&data).unwrap().preferences,
            p
        );
        let json: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
        assert!(json.get("profiles").is_none());
    }
}
