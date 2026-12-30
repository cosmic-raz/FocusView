//! Ephemeral stable row identity for configuration editing. No filesystem or GUI operations.
use focusview_external_apps::{App, Config, MAX_APPS};
pub(super) struct Row {
    pub id: u64,
    pub app: App,
}
pub(super) struct Draft {
    pub rows: Vec<Row>,
    pub selected: Option<u64>,
    pub switch_to_external: bool,
    next: u64,
}
impl Draft {
    pub fn new(config: &Config) -> Self {
        let rows: Vec<_> = config
            .apps
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, app)| Row {
                id: i as u64 + 1,
                app,
            })
            .collect();
        Self {
            selected: rows.first().map(|r| r.id),
            next: rows.len() as u64,
            rows,
            switch_to_external: config.switch_to_external,
        }
    }
    pub fn add(&mut self, app: App) -> Result<(), String> {
        if self.rows.len() == MAX_APPS {
            return Err("The 64-application limit is reached.".into());
        }
        let id = self
            .next
            .checked_add(1)
            .ok_or("Application row identity exhausted")?;
        self.next = id;
        self.rows.push(Row { id, app });
        self.selected = Some(id);
        Ok(())
    }
    pub fn index(&self) -> Option<usize> {
        let id = self.selected?;
        self.rows.iter().position(|r| r.id == id)
    }
    pub fn move_selected(&mut self, delta: isize) {
        let Some(index) = self.index() else {
            return;
        };
        let destination = index.saturating_add_signed(delta).min(self.rows.len() - 1);
        self.rows.swap(index, destination);
    }
    pub fn remove_selected(&mut self) {
        let Some(index) = self.index() else {
            return;
        };
        self.rows.remove(index);
        self.selected = self
            .rows
            .get(index.min(self.rows.len().saturating_sub(1)))
            .map(|r| r.id);
    }
    pub fn config(&self) -> Result<Config, String> {
        let source = Config {
            apps: self
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| App {
                    order: i as i32,
                    ..r.app.clone()
                })
                .collect(),
            switch_to_external: self.switch_to_external,
        };
        let normalized = source.normalized();
        if normalized.apps.len() != self.rows.len() {
            return Err("Each app needs a unique .exe path and a valid, short name.".into());
        }
        Ok(normalized)
    }
    pub fn merge_detected(&mut self, apps: Vec<App>) {
        for app in apps {
            let Ok(path) = focusview_external_apps::executable(&app.executable) else {
                continue;
            };
            let Some(text) = path.to_str() else {
                continue;
            };
            let key = focusview_ordering::ordinal_key(text);
            if self.rows.iter().any(|r| {
                r.app
                    .executable
                    .to_str()
                    .is_some_and(|p| focusview_ordering::ordinal_key(p) == key)
            }) {
                continue;
            }
            if self.add(app).is_err() {
                break;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str) -> App {
        App {
            display_name: name.into(),
            executable: format!(r"C:\owned\{name}.exe").into(),
            ..Default::default()
        }
    }
    #[test]
    fn row_identity_survives_path_edits_and_reordering_and_is_not_reused() {
        let mut draft = Draft::new(&Config {
            apps: vec![app("a"), app("b")],
            ..Default::default()
        });
        let first = draft.selected.unwrap();
        draft.rows[0].app.executable = r"C:\owned\new.exe".into();
        draft.move_selected(1);
        assert_eq!(draft.selected, Some(first));
        assert_eq!(draft.index(), Some(1));
        draft.remove_selected();
        draft.add(app("c")).unwrap();
        assert_ne!(draft.selected, Some(first));
        assert_eq!(
            draft
                .config()
                .unwrap()
                .apps
                .iter()
                .map(|a| a.order)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
    }
    #[test]
    fn invalid_or_duplicate_drafts_are_rejected_without_changing_confirmed_settings() {
        let confirmed = Config {
            apps: vec![app("a"), app("b")],
            ..Default::default()
        };
        let mut draft = Draft::new(&confirmed);
        draft.rows[1].app.executable = draft.rows[0].app.executable.clone();
        assert!(draft.config().is_err());
        assert_eq!(confirmed.apps[1].display_name, "b");
        draft.rows[1].app.executable = r"C:\owned\script.cmd".into();
        assert!(draft.config().is_err());
        draft.selected = Some(draft.rows[1].id);
        draft.remove_selected();
        assert!(draft.config().is_ok());
    }
    #[test]
    fn detected_duplicates_preserve_disabled_manual_names_and_capacity_is_bounded() {
        let mut original = app("a");
        original.enabled = false;
        original.display_name = "My Editor".into();
        let mut draft = Draft::new(&Config {
            apps: vec![original],
            switch_to_external: false,
        });
        draft.merge_detected(vec![app("a"), app("b")]);
        assert_eq!(draft.rows.len(), 2);
        assert!(!draft.rows[0].app.enabled);
        assert_eq!(draft.rows[0].app.display_name, "My Editor");
        assert!(!draft.switch_to_external);
        for i in 2..64 {
            draft.add(app(&format!("app-{i}"))).unwrap();
        }
        assert!(draft.add(app("overflow")).is_err());
        assert_eq!(draft.rows.len(), 64);
    }
}
