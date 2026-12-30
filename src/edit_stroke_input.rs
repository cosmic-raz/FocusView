//! Complete short gestures can arrive between two GUI frames. Retain their
//! ordered samples without depending on the final drag-state snapshot.
use eframe::egui::{Event, PointerButton, Pos2, Rect};

pub(super) struct Packet {
    pub start: Pos2,
    pub points: Vec<[f32; 2]>,
}

pub(super) fn completed(events: &[Event], image: Rect) -> Vec<Packet> {
    packets(events, image, 2)
}

pub(super) fn packets(events: &[Event], image: Rect, min_points: usize) -> Vec<Packet> {
    let normalize = |point: Pos2| {
        [
            ((point.x - image.left()) / image.width()).clamp(0., 1.),
            ((point.y - image.top()) / image.height()).clamp(0., 1.),
        ]
    };
    let mut active: Option<Packet> = None;
    let mut ready = Vec::new();
    for event in events.iter().take(16_384) {
        let (point, release) = match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                ..
            } => {
                active = image.contains(*pos).then(|| Packet {
                    start: *pos,
                    points: vec![normalize(*pos)],
                });
                continue;
            }
            Event::PointerMoved(point) => (*point, false),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                ..
            } => (*pos, true),
            Event::PointerGone => {
                active = None;
                continue;
            }
            _ => continue,
        };
        if let Some(packet) = &mut active {
            let point = normalize(point);
            if packet.points.len() < 2048
                && packet.points.last().is_none_or(|last| {
                    (last[0] - point[0]).abs() + (last[1] - point[1]).abs() > 0.001
                })
            {
                packet.points.push(point);
            }
        }
        if release
            && let Some(packet) = active.take()
            && packet.points.len() >= min_points
        {
            ready.push(packet);
            if ready.len() == 16 {
                break;
            }
        }
    }
    ready
}
