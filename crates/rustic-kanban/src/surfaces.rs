//! The app's surface layers, which the theme doesn't name.
//!
//! The dark theme draws the window, group boxes and popovers in one colour, so a
//! board would have no depth: columns and cards would only be outlines. These
//! layers are derived from the theme's own background and foreground, so they
//! follow any theme (light, dark or custom) rather than fixing a palette here.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// Background colours for the layers between the window and an overlay.
pub(crate) struct Surfaces {
    /// One step above the window: board columns, summary tiles, project cards.
    pub(crate) panel: Hsla,
    /// Two steps above: cards on a board, which sit inside a panel.
    pub(crate) raised: Hsla,
}

/// Each layer mixes a little more of the foreground into the background, so the
/// steps stay even and keep the theme's hue.
pub(crate) fn surfaces(cx: &App) -> Surfaces {
    let theme = cx.theme();
    Surfaces {
        panel: theme.background.blend(theme.foreground.alpha(0.035)),
        raised: theme.background.blend(theme.foreground.alpha(0.08)),
    }
}
