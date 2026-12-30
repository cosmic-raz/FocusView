//! Fixed displayed-view OS destinations. No I/O or web handoffs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handoff {
    Print,
    Wallpaper,
    LockScreen,
    CopyDisplayed,
}
impl Handoff {
    pub const ALL: [Self; 4] = [
        Self::Print,
        Self::Wallpaper,
        Self::LockScreen,
        Self::CopyDisplayed,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Print => "Print…",
            Self::Wallpaper => "Set as desktop background",
            Self::LockScreen => "Set as lock screen",
            Self::CopyDisplayed => "Copy displayed image",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            Self::Print => "print",
            Self::Wallpaper => "wallpaper",
            Self::LockScreen => "lock-screen",
            Self::CopyDisplayed => "clipboard",
        }
    }
    pub fn personalization(self) -> bool {
        matches!(self, Self::Wallpaper | Self::LockScreen)
    }
}
