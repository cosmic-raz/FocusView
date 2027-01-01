//! Non-destructive AI → Editor tonal grade proposal parser and formatter.
use focusview_edit::edit_model::{Adjustments, TonalFilter};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct GradeProposal {
    pub title: String,
    pub adjustments: Adjustments,
    pub summary: Vec<(String, String)>,
}

/// Extracts an optional `focusview-grade` fenced JSON block from an AI reply,
/// returning `(cleaned_prose, Option<GradeProposal>)`.
pub fn extract_grade(text: &str) -> (String, Option<GradeProposal>) {
    let mut best: Option<(usize, usize, GradeProposal)> = None;
    let mut cursor = 0usize;
    while let Some(rel_start) = text[cursor..].find("```") {
        let fence_start = cursor + rel_start;
        let after_ticks = fence_start + 3;
        let Some(nl_rel) = text[after_ticks..].find('\n') else {
            break;
        };
        let lang = text[after_ticks..after_ticks + nl_rel]
            .trim()
            .to_ascii_lowercase();
        let body_start = after_ticks + nl_rel + 1;
        let Some(close_rel) = text[body_start..].find("```") else {
            break;
        };
        let body_end = body_start + close_rel;
        let fence_end = body_end + 3;
        let body = text[body_start..body_end].trim();
        if (lang == "focusview-grade" || lang == "json" || lang.is_empty())
            && let Some(proposal) = parse_grade_json(body)
        {
            best = Some((fence_start, fence_end, proposal));
            break;
        }
        cursor = fence_end;
    }

    let Some((start, end, proposal)) = best else {
        return (text.to_owned(), None);
    };
    let mut cleaned = String::with_capacity(text.len());
    cleaned.push_str(text[..start].trim_end());
    let tail = text[end..].trim_start();
    if !cleaned.is_empty() && !tail.is_empty() {
        cleaned.push_str("\n\n");
    }
    cleaned.push_str(tail);
    (cleaned, Some(proposal))
}

fn parse_grade_json(raw: &str) -> Option<GradeProposal> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let obj = value.as_object()?;
    let mut adj = Adjustments::default();
    let mut matched_any = false;

    let mut read_f32 = |key: &str, target: &mut f32| {
        if let Some(v) = obj.get(key).and_then(Value::as_f64)
            && v.is_finite()
        {
            *target = v as f32;
            matched_any = true;
        }
    };

    read_f32("exposure", &mut adj.exposure);
    read_f32("brightness", &mut adj.brightness);
    read_f32("contrast", &mut adj.contrast);
    read_f32("highlights", &mut adj.highlights);
    read_f32("shadows", &mut adj.shadows);
    read_f32("saturation", &mut adj.saturation);
    read_f32("warmth", &mut adj.warmth);
    if !obj.contains_key("warmth") {
        read_f32("temperature", &mut adj.warmth);
    }
    read_f32("tint", &mut adj.tint);
    read_f32("fade", &mut adj.fade);
    read_f32("grain", &mut adj.grain);
    read_f32("sharpness", &mut adj.sharpness);
    read_f32("clarity", &mut adj.clarity);
    read_f32("vignette", &mut adj.vignette);
    read_f32("filter_strength", &mut adj.filter_strength);

    if let Some(auto) = obj.get("auto_enhance").and_then(Value::as_bool) {
        adj.auto_enhance = auto;
        matched_any = true;
    }
    if let Some(filter_name) = obj.get("filter").and_then(Value::as_str)
        && let Some(filter) = parse_filter(filter_name)
    {
        adj.filter = filter;
        matched_any = true;
    }

    if !matched_any {
        return None;
    }
    let adj = adj.sanitized();
    if adj.is_identity() {
        return None;
    }

    let title = obj
        .get("name")
        .or_else(|| obj.get("look"))
        .or_else(|| obj.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Suggested Color Grade")
        .chars()
        .take(48)
        .collect();

    let mut summary = Vec::new();
    if adj.filter != TonalFilter::None {
        summary.push((
            "Look".into(),
            format!(
                "{} ({:.0}%)",
                adj.filter.display_name(),
                adj.filter_strength
            ),
        ));
    }
    if adj.exposure.abs() >= 0.01 {
        summary.push(("Exposure".into(), format!("{:+.2} EV", adj.exposure)));
    }
    for (label, val) in [
        ("Contrast", adj.contrast),
        ("Highlights", adj.highlights),
        ("Shadows", adj.shadows),
        ("Brightness", adj.brightness),
        ("Warmth", adj.warmth),
        ("Tint", adj.tint),
        ("Saturation", adj.saturation),
        ("Clarity", adj.clarity),
        ("Fade", adj.fade),
        ("Grain", adj.grain),
        ("Sharpness", adj.sharpness),
        ("Vignette", adj.vignette),
    ] {
        if val.abs() >= 0.5 {
            summary.push((label.into(), format!("{:+.0}", val)));
        }
    }
    if adj.auto_enhance {
        summary.push(("Auto".into(), "On".into()));
    }

    Some(GradeProposal {
        title,
        adjustments: adj,
        summary,
    })
}

fn parse_filter(name: &str) -> Option<TonalFilter> {
    let trimmed = name.trim();
    TonalFilter::ALL.into_iter().find(|f| {
        f.display_name().eq_ignore_ascii_case(trimmed) || f.label().eq_ignore_ascii_case(trimmed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_sanitizes_focusview_grade_block() {
        let reply = "Warm up the midtones and lift shadows slightly.\n\n```focusview-grade\n{\"name\":\"Golden Film\",\"exposure\":0.35,\"contrast\":14,\"shadows\":22,\"warmth\":18,\"filter\":\"Film\",\"filter_strength\":65}\n```\n\nTry tweaking clarity to taste.";
        let (prose, proposal) = extract_grade(reply);
        assert!(!prose.contains("focusview-grade"));
        assert!(prose.contains("Warm up the midtones"));
        assert!(prose.contains("Try tweaking clarity"));
        let grade = proposal.expect("grade parsed");
        assert_eq!(grade.title, "Golden Film");
        assert!((grade.adjustments.exposure - 0.35).abs() < 0.001);
        assert_eq!(grade.adjustments.filter, TonalFilter::Film);
        assert_eq!(grade.adjustments.filter_strength, 65.0);
        assert!(!grade.summary.is_empty());
    }
}
