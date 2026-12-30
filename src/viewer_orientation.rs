//! Save-before-presentation coordination. Shared D4 math remains GUI-free;
//! settings, raw decoder/cache identities and pixel consumers keep their owners.
use super::*;
use crate::{
    preferences_runtime::{Receipt, SaveId},
    preferences_transforms::Transforms,
};
use focusview_edit::Orientation;
pub(crate) fn image_mesh(
    texture: egui::TextureId,
    rect: Rect,
    orientation: Orientation,
) -> egui::Mesh {
    let mut mesh = egui::Mesh::with_texture(texture);
    let positions = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    for (pos, uv) in positions.into_iter().zip(orientation.uv_corners()) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: pos2(uv[0], uv[1]),
            color: Color32::WHITE,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

pub(super) enum Change {
    Rotate,
    Flip,
}
struct Intent {
    id: SaveId,
    path: PathBuf,
    before: Orientation,
    after: Orientation,
    fit: bool,
}
pub(super) struct State {
    pub(super) confirmed: Transforms,
    pending: Option<Intent>,
    pub(super) epoch: Arc<AtomicU64>,
}
impl State {
    pub(super) fn new(confirmed: Transforms) -> Self {
        Self {
            confirmed,
            pending: None,
            epoch: Arc::new(AtomicU64::new(1)),
        }
    }
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }
}
impl Viewer {
    pub(super) fn relocate_preferences(&mut self, old: &Path, new: &Path) {
        self.preferences.relocate(old, new);
        let mut confirmed = self.orientation.confirmed.clone();
        confirmed.relocate(old, new);
        self.set_confirmed_orientation(confirmed);
        self.queue_current_settings();
    }
    pub(super) fn remove_orientation(&mut self, path: &Path) {
        self.preferences.viewer_transforms.remove_tree(path);
        let mut confirmed = self.orientation.confirmed.clone();
        confirmed.remove_tree(path);
        self.set_confirmed_orientation(confirmed);
        self.queue_current_settings();
    }
    fn queue_current_settings(&mut self) {
        let snapshot = self.settings_snapshot();
        if let Some(settings) = &mut self.settings {
            let _ = settings.queue(snapshot);
        }
    }
    pub(super) fn displayed_size(&self, shown: &Presented) -> [u32; 2] {
        self.orientation
            .confirmed
            .get(&shown.path)
            .dimensions(shown.source_size)
    }
    pub(super) fn can_orient(&self) -> bool {
        if let Some(editor) = &self.editor {
            return editor.can_orient();
        }
        self.settings
            .as_ref()
            .is_some_and(|s| s.loaded && !s.readonly)
            && !self.orientation.pending()
            && self.editor.is_none()
            && !self.folder_loading
            && !self.file_worker.busy
            && self.file_dialog.is_none()
            && self.live_refresh.is_none()
            && self.pending_changes.is_none()
            && !self.panes[self.nav.active.index()].loading
            && self.panes[self.nav.active.index()]
                .presented
                .as_ref()
                .is_some_and(|shown| {
                    self.nav
                        .selected_path(self.nav.active)
                        .is_some_and(|path| crate::live_folder::same_path(path, &shown.path))
                })
    }
    pub(super) fn change_orientation(&mut self, change: Change) {
        if !self.can_orient() {
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.orient(matches!(change, Change::Rotate));
            return;
        }
        let path = self.nav.selected_path(self.nav.active).unwrap().clone();
        let before = self.orientation.confirmed.get(&path);
        let (after, fit) = match change {
            Change::Rotate => (before.clockwise(), true),
            Change::Flip => (before.flip_displayed_horizontally(), false),
        };
        if let Err(error) = self.preferences.viewer_transforms.set(&path, after) {
            self.global_message = error;
            return;
        }
        let snapshot = self.settings_snapshot();
        if let Some(id) = self.settings.as_mut().and_then(|s| s.queue(snapshot)) {
            self.orientation.pending = Some(Intent {
                id,
                path,
                before,
                after,
                fit,
            });
            self.global_message = "Saving viewer orientation…".into();
        } else {
            let _ = self.preferences.viewer_transforms.set(&path, before);
            self.global_message =
                "Viewer orientation was not changed because settings are unavailable.".into();
        }
    }
    pub(super) fn set_confirmed_orientation(&mut self, transforms: Transforms) {
        if transforms != self.orientation.confirmed {
            self.orientation.confirmed = transforms;
            self.orientation.epoch.fetch_add(1, Ordering::AcqRel);
            self.analysis.presentation_changed();
        }
    }
    /// Return true when a rejected intent was restored and a queued autosave
    /// must be replaced before the settings worker dispatches again.
    pub(super) fn orientation_receipt(
        &mut self,
        id: SaveId,
        result: &Result<Box<Receipt>, String>,
    ) -> bool {
        if self.orientation.pending.as_ref().is_some_and(|p| id < p.id) {
            return false;
        }
        match result {
            Ok(receipt) => {
                // A rename or newer complete snapshot can supersede an earlier
                // save. Never publish its stale map over the current intent.
                if receipt.preferences.viewer_transforms != self.preferences.viewer_transforms {
                    return false;
                }
                if let Some(intent) = &self.orientation.pending
                    && receipt.preferences.viewer_transforms.get(&intent.path) != intent.after
                {
                    return false;
                }
                self.set_confirmed_orientation(receipt.preferences.viewer_transforms.clone());
                if let Some(intent) = self.orientation.pending.take() {
                    if intent.fit {
                        for surface in &mut self.panes {
                            if surface.presented.as_ref().is_some_and(|p| {
                                crate::live_folder::same_path(&p.path, &intent.path)
                            }) {
                                surface.view.fit();
                            }
                        }
                        if self
                            .nav
                            .selected_path(self.nav.active)
                            .is_some_and(|p| crate::live_folder::same_path(p, &intent.path))
                        {
                            self.sync_view();
                        }
                    }
                    self.global_message =
                        "Viewer orientation saved. Original image unchanged.".into();
                }
                false
            }
            Err(_) => {
                if let Some(intent) = self.orientation.pending.take() {
                    let _ = self
                        .preferences
                        .viewer_transforms
                        .set(&intent.path, intent.before);
                    true
                } else {
                    false
                }
            }
        }
    }
    pub(super) fn viewer_model_input(&self, path: PathBuf) -> crate::model_input::ModelInput {
        let orientation = self.orientation.confirmed.get(&path);
        if orientation.is_identity() {
            return crate::model_input::ModelInput::original(path);
        }
        crate::model_input::ModelInput {
            path,
            edits: Some(focusview_edit::InputEdits::ViewerOrientation(orientation)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_gpu_mesh_preserves_winding_bounds_and_all_eight_source_corner_mappings() {
        let cases = [
            (0, false, [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]),
            (0, true, [[1., 0.], [0., 0.], [0., 1.], [1., 1.]]),
            (1, false, [[0., 1.], [0., 0.], [1., 0.], [1., 1.]]),
            (1, true, [[1., 1.], [1., 0.], [0., 0.], [0., 1.]]),
            (2, false, [[1., 1.], [0., 1.], [0., 0.], [1., 0.]]),
            (2, true, [[0., 1.], [1., 1.], [1., 0.], [0., 0.]]),
            (3, false, [[1., 0.], [1., 1.], [0., 1.], [0., 0.]]),
            (3, true, [[0., 0.], [0., 1.], [1., 1.], [1., 0.]]),
        ];
        let rect = Rect::from_min_size(pos2(17., 23.), vec2(350., 140.));
        let positions = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        for (turns, flip, corners) in cases {
            let mesh = image_mesh(
                egui::TextureId::Managed(13),
                rect,
                Orientation::from_parts(turns, flip),
            );
            assert_eq!(mesh.texture_id, egui::TextureId::Managed(13));
            assert_eq!(mesh.indices, vec![0, 1, 2, 0, 2, 3]);
            assert_eq!(mesh.vertices.len(), 4);
            for ((vertex, position), uv) in mesh.vertices.iter().zip(positions).zip(corners) {
                assert_eq!(vertex.pos, position);
                assert_eq!(vertex.uv, pos2(uv[0], uv[1]));
                assert_eq!(vertex.color, Color32::WHITE);
            }
        }
    }
}
