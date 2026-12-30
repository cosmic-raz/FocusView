//! Pure viewer navigation model. One selection and request generation per pane.
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum Pane {
    #[default]
    Primary,
    Compare,
}
impl Pane {
    pub const fn index(self) -> usize {
        match self {
            Pane::Primary => 0,
            Pane::Compare => 1,
        }
    }
    pub const fn other(self) -> Self {
        match self {
            Pane::Primary => Pane::Compare,
            Pane::Compare => Pane::Primary,
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Pane::Primary => "LEFT",
            Pane::Compare => "RIGHT",
        }
    }
}

#[derive(Debug)]
pub struct Navigation {
    pub files: Vec<PathBuf>,
    pub selected: [Option<usize>; 2],
    pub generations: [u64; 2],
    pub active: Pane,
    pub compare: bool,
    pub linked: bool,
    pub wipe: bool,
    pub wipe_fraction: f32,
}
pub(crate) const WIPE_MIN: f32 = 0.02;
pub(crate) const WIPE_MAX: f32 = 0.98;

impl Default for Navigation {
    fn default() -> Self {
        Self {
            files: vec![],
            selected: [None, None],
            generations: [0, 0],
            active: Pane::Primary,
            compare: false,
            linked: false,
            wipe: false,
            wipe_fraction: 0.5,
        }
    }
}
impl Navigation {
    pub fn replace_folder(&mut self, files: Vec<PathBuf>, selected: Option<usize>) {
        self.generations[0] = self.generations[0].wrapping_add(1);
        self.generations[1] = self.generations[1].wrapping_add(1);
        self.files = files;
        self.selected = [selected.filter(|&i| i < self.files.len()), None];
        self.active = Pane::Primary;
        self.compare = false;
        self.linked = false;
        self.wipe = false;
        self.wipe_fraction = 0.5;
    }
    pub fn selected_path(&self, pane: Pane) -> Option<&PathBuf> {
        self.selected[pane.index()].and_then(|i| self.files.get(i))
    }
    pub fn begin(&mut self, pane: Pane, index: usize) -> Option<(u64, PathBuf)> {
        if pane == Pane::Compare && !self.compare {
            return None;
        }
        let path = self.files.get(index)?.clone();
        self.selected[pane.index()] = Some(index);
        let generation = &mut self.generations[pane.index()];
        *generation = generation.wrapping_add(1);
        Some((*generation, path))
    }
    pub fn is_current(&self, pane: Pane, generation: u64, path: &std::path::Path) -> bool {
        (pane == Pane::Primary || self.compare)
            && self.generations[pane.index()] == generation
            && self.selected_path(pane).is_some_and(|p| p == path)
    }
    pub fn adjacent(&self, pane: Pane, delta: isize) -> Option<usize> {
        let current = self.selected[pane.index()]?;
        let len = isize::try_from(self.files.len()).ok()?;
        if len == 0 {
            return None;
        }
        Some((isize::try_from(current).ok()? + delta).rem_euclid(len) as usize)
    }
    pub fn switch_active(&mut self) {
        if self.compare {
            self.active = self.active.other();
        }
    }
    pub fn activate(&mut self, pane: Pane) {
        if self.compare || pane == Pane::Primary {
            self.active = pane;
        }
    }
    pub fn toggle_compare(&mut self, next: Option<usize>) -> Option<usize> {
        if self.compare {
            self.compare = false;
            self.wipe = false;
            self.linked = false;
            self.active = Pane::Primary;
            self.generations[1] = self.generations[1].wrapping_add(1);
            return None;
        }
        if self.files.len() < 2 {
            return None;
        }
        let primary = self.selected[0].unwrap_or(0);
        let initial = next
            .filter(|&index| index != primary && index < self.files.len())
            .unwrap_or((primary + 1) % self.files.len());
        self.open_compare(initial);
        Some(initial)
    }
    pub fn open_compare(&mut self, candidate: usize) {
        self.compare = true;
        self.active = Pane::Compare;
        self.selected[Pane::Compare.index()] = Some(candidate);
    }
    pub fn toggle_wipe(&mut self) {
        if self.compare {
            self.wipe = !self.wipe;
            if self.wipe {
                self.linked = true;
                self.wipe_fraction = 0.5;
            }
        }
    }
    pub fn set_wipe_fraction(&mut self, fraction: f32) {
        if fraction.is_finite() {
            self.wipe_fraction = fraction.clamp(WIPE_MIN, WIPE_MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn nav() -> Navigation {
        let mut n = Navigation::default();
        n.replace_folder(
            (0..4)
                .map(|i| PathBuf::from(format!("image{i}.png")))
                .collect(),
            Some(1),
        );
        n
    }
    #[test]
    fn wraparound_navigation_is_per_pane() {
        let mut n = nav();
        assert_eq!(n.adjacent(Pane::Primary, -2), Some(3));
        n.selected[1] = n.selected[0];
        assert_eq!(n.toggle_compare(None), Some(2));
        assert_eq!(n.adjacent(Pane::Compare, 1), Some(3));
        assert_eq!(n.selected[0], Some(1));
        assert_eq!(n.active, Pane::Compare);
        n.switch_active();
        assert_eq!(n.active, Pane::Primary);
    }
    #[test]
    fn stale_pane_and_folder_responses_are_rejected() {
        let mut n = nav();
        let (left_gen, left_path) = n.begin(Pane::Primary, 0).unwrap();
        assert!(n.is_current(Pane::Primary, left_gen, &left_path));
        n.toggle_compare(None);
        let (right_gen, right_path) = n.begin(Pane::Compare, 2).unwrap();
        n.begin(Pane::Primary, 3);
        assert!(!n.is_current(Pane::Primary, left_gen, &left_path));
        assert!(n.is_current(Pane::Compare, right_gen, &right_path));
        n.replace_folder(vec![PathBuf::from("replacement.png")], Some(0));
        assert!(!n.is_current(Pane::Compare, right_gen, &right_path));
    }
    #[test]
    fn compare_wipe_link_and_exit_are_consistent() {
        let mut n = nav();
        n.toggle_compare(Some(0));
        assert_eq!(n.selected, [Some(1), Some(0)]);
        n.toggle_wipe();
        assert!(n.wipe && n.linked);
        n.set_wipe_fraction(2.0);
        assert_eq!(n.wipe_fraction, WIPE_MAX);
        n.toggle_wipe();
        n.toggle_wipe();
        assert_eq!(n.wipe_fraction, 0.5);
        n.toggle_compare(None);
        assert!(!n.wipe && !n.linked && !n.compare);
        assert_eq!(n.active, Pane::Primary);
        assert_eq!(n.begin(Pane::Compare, 0), None);
    }
}
