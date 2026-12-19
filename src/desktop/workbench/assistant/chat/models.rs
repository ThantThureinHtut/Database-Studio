use super::*;
use crate::desktop::assistant::{Effort, Model};

#[derive(Default)]
pub(in crate::desktop::workbench) struct Catalog {
    pub(super) entries: Vec<Model>,
    selected: Option<usize>,
    pub(super) effort: Effort,
    pub(in crate::desktop::workbench) error: Option<&'static str>,
    generation: u64,
    load: Option<tokio::task::AbortHandle>,
}

impl Drop for Catalog {
    fn drop(&mut self) {
        if let Some(job) = self.load.take() {
            job.abort();
        }
    }
}
impl Catalog {
    fn invalidate(&mut self) {
        if let Some(job) = self.load.take() {
            job.abort();
        }
        self.entries.clear();
        self.error = None;
        self.selected = None;
        self.effort = Effort::Default;
        self.generation = self.generation.wrapping_add(1);
    }
    fn finish(&mut self, generation: u64, result: Result<Vec<Model>, &'static str>) {
        if self.generation != generation {
            return;
        }
        self.load = None;
        match result {
            Ok(list) => {
                self.selected = (list.len() == 1).then_some(0);
                self.entries = list;
            }
            Err(e) => self.error = Some(e),
        }
    }
    pub(super) fn selected(&self) -> Option<&Model> {
        self.selected.and_then(|i| self.entries.get(i))
    }
    pub(super) fn loading(&self) -> bool {
        self.load.is_some()
    }
    pub(in crate::desktop::workbench) fn status(&self) -> String {
        if self.loading() {
            "Loading models…".into()
        } else if let Some(error) = self.error {
            error.into()
        } else if let Some(m) = self.selected() {
            m.id.clone()
        } else {
            format!("{} models · Choose in chat", self.entries.len())
        }
    }
    pub(super) fn choose(&mut self, name: &str) {
        if let Some(index) = self.entries.iter().position(|m| m.id == name)
            && self.selected != Some(index)
        {
            self.selected = Some(index);
            self.effort = Effort::Default;
        }
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn refresh_models(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = self.ai.provider;
        let key = &self.ai.keys[p as usize];
        let catalog = &mut self.ai.catalog;
        catalog.invalidate();
        cx.notify();
        if key.is_empty() {
            return;
        }
        let Some(rt) = runtime() else {
            catalog.error = Some("Model discovery unavailable.");
            return;
        };
        let generation = catalog.generation;
        let key = key.clone();
        let job = rt.spawn(async move {
            tokio::time::timeout(
                std::time::Duration::from_secs(25),
                assistant::discover(p, key),
            )
            .await
            .unwrap_or(Err("Listing models timed out. Try Refresh."))
        });
        catalog.load = Some(job.abort_handle());
        cx.spawn_in(w, async move |owner, cx| {
            let result = job.await.unwrap_or(Err("Model discovery was interrupted."));
            let _ = owner.update(cx, |view, cx| {
                if view.ai.catalog.generation != generation {
                    return;
                }
                view.ai.catalog.finish(generation, result);
                if let Some(chat) = &view.chat {
                    chat.update(cx, |s, cx| {
                        s.prepared = None;
                        s.picker.reset_selection();
                        cx.notify();
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, Effort, Model, Provider};
    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            provider: Provider::Gemini,
            levels: vec![Effort::Default, Effort::Low],
        }
    }
    #[test]
    fn key_switch_drops_old_models_even_on_late_response() {
        let mut c = Catalog::default();
        c.finish(0, Ok(vec![model("one")]));
        assert_eq!(c.selected().unwrap().id, "one");
        c.invalidate();
        c.finish(0, Ok(vec![model("stale")]));
        assert!(c.selected().is_none() && c.entries.is_empty());
        c.finish(1, Ok(vec![model("two"), model("three")]));
        assert!(c.selected().is_none());
        c.choose("three");
        c.effort = Effort::Low;
        c.choose("two");
        assert_eq!(c.effort, Effort::Default);
        c.choose("unknown");
        assert_eq!(c.selected().unwrap().id, "two");
    }
}
