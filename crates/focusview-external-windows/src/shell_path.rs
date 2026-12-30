//! Windows shell spelling for captured filesystem paths; no I/O or target fallback.
#![forbid(unsafe_code)]
use crate::Result;
use std::path::Path;

fn representable(part: &str) -> bool {
    if part.ends_with([' ', '.'])
        || part
            .chars()
            .any(|c| c.is_control() || r#"<>:"|?*/"#.contains(c))
    {
        return false;
    }
    let base = part
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return false;
    }
    if let Some(number) = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        && matches!(
            number,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"
        )
    {
        return false;
    }
    true
}
/// Shell APIs do not universally accept the verbatim namespace used by native
/// canonicalization. Convert only drive/UNC names with the same ordinary spelling.
/// Refuse names that the shell could normalize to a different file.
pub(crate) fn source(path: &Path) -> Result<String> {
    let text = path.to_str().ok_or("Source path is not Unicode")?;
    if text.contains('\0')
        || text
            .encode_utf16()
            .take(focusview_external_apps::MAX_PATH + 1)
            .count()
            > focusview_external_apps::MAX_PATH
    {
        return Err("Source path exceeds the Windows text budget.".into());
    }
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return Ok(text.to_owned());
    };
    let (ordinary, skip) = if rest
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
    {
        let tail = &rest[4..];
        let mut parts = tail.split('\\');
        if parts.next().is_none_or(str::is_empty) || parts.next().is_none_or(str::is_empty) {
            return Err("The Windows picker requires a complete network file path.".into());
        }
        (format!(r"\\{tail}"), 4)
    } else if rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && rest.as_bytes().get(1..3) == Some(b":\\")
    {
        (rest.to_owned(), 1)
    } else {
        return Err("The Windows picker cannot represent this source namespace. Use a configured application.".into());
    };
    if ordinary
        .split('\\')
        .skip(skip)
        .any(|part| !part.is_empty() && !representable(part))
    {
        return Err("The Windows picker cannot represent this exact file name. Use a configured application.".into());
    }
    Ok(ordinary)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_shell_paths_preserve_unicode_literals_drive_and_unc_targets() {
        for (input, expected) in [
            (
                r"C:\owned\বাংলা & source [literal].png",
                r"C:\owned\বাংলা & source [literal].png",
            ),
            (
                r"\\?\C:\owned\বাংলা & source [literal].png",
                r"C:\owned\বাংলা & source [literal].png",
            ),
            (
                r"\\?\c:\owned space\source.png",
                r"c:\owned space\source.png",
            ),
            (
                r"\\?\UNC\server\share\owned & literal.png",
                r"\\server\share\owned & literal.png",
            ),
            (r"\\?\unc\server\share\বাংলা.png", r"\\server\share\বাংলা.png"),
        ] {
            assert_eq!(source(Path::new(input)).unwrap(), expected);
        }
    }
    #[test]
    fn external_shell_conversion_refuses_names_that_could_retarget_or_change_namespace() {
        for input in [
            r"\\?\C:\owned\image.png.",
            r"\\?\C:\owned \image.png",
            r"\\?\C:\owned\CON.png",
            r"\\?\C:\owned\LPT².png",
            r"\\?\C:\owned\..\image.png",
            r"\\?\C:\owned\.\image.png",
            r"\\?\C:\owned\file:stream.png",
            r"\\?\GLOBALROOT\Device\owned.png",
            r"\\?\Volume{owned}\image.png",
            r"\\?\UNC\\image.png",
        ] {
            assert!(
                source(Path::new(input)).is_err(),
                "Must refuse ambiguous conversion: {input}"
            );
        }
    }
    #[test]
    fn external_shell_text_budget_is_utf16_and_does_not_open_the_file() {
        assert!(source(Path::new("bad\0source")).is_err());
        assert!(source(Path::new(&format!(r"\\?\C:\{}.png", "😀".repeat(16384)))).is_err());
        let path = format!(r"\\?\C:\{}.png", "中".repeat(20000));
        assert!(source(Path::new(&path)).is_ok());
    }
}
