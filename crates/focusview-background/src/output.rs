use crate::{Effect, Result, Subject, check, render};
use focusview_image_output::Destination;
use focusview_matte::Stroke;
use std::{path::Path, sync::atomic::AtomicBool};
pub fn export(
    subject: &Subject,
    effect: Effect,
    strokes: &[Stroke],
    path: &Path,
    cancel: &AtomicBool,
) -> Result<[u32; 2]> {
    check(cancel)?;
    let destination = Destination::new(path)?;
    let image = render(subject, effect, strokes, None, cancel)?;
    subject.verify(cancel)?;
    subject.proof.publish_png(
        destination,
        [image.width, image.height],
        &image.rgba,
        cancel,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn destination_created_after_admission_is_never_overwritten() {
        let fixture = crate::tests::Fixture::new();
        let cancel = AtomicBool::new(false);
        let path = fixture.root.join("late.png");
        let destination = Destination::new(&path).unwrap();
        let image = render(&fixture.subject, Effect::Remove, &[], None, &cancel).unwrap();
        fs::write(&path, b"independent later writer").unwrap();
        assert!(
            fixture
                .subject
                .proof
                .publish_png(
                    destination,
                    [image.width, image.height],
                    &image.rgba,
                    &cancel
                )
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"independent later writer");
        assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 2);
    }
}
