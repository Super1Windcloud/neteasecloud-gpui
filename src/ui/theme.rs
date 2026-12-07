use gpui::{App, Global, Hsla, Pixels, Window, WindowAppearance, px, rgb};
use gpui_kit::component::{Theme, ThemeMode};

pub(super) use crate::persistence::AppearancePreference;
use crate::persistence::Persistence;

struct Appearance {
    preference: AppearancePreference,
    persistence: Persistence,
}

impl Global for Appearance {}

/// Dolphin 字体在 .ttf **内部**声明的 family 名称。
///
/// 文本系统按这个名字查找字体，与文件名无关；文件名是 `dolphin.ttf`，
/// 但内部的 family 是 `Dolphin`，而且匹配是大小写敏感的，写错就静默回退到系统字体。
///
/// 用于特殊位置都数字和部分字母，例如封面上的播放量
pub const DOLPHIN_FAMILY: &str = "Dolphin";

#[derive(Clone, Copy)]
pub enum IconSize {
    Small,
    Middle,
    Large,
}

impl IconSize {
    pub const fn pixels(self) -> Pixels {
        match self {
            Self::Small => px(20.),
            Self::Middle => px(22.),
            Self::Large => px(24.),
        }
    }
}

/// 有底色按钮按下（active）时的整体 `opacity`。
///
/// 这是交互反馈而不是配色，所以不放进 `ColorTokens`、不随主题变化，全站按钮统一一个值。
/// 它作用于元素本身及其所有子元素，因此只适合有底色的按钮，别用在无底色的图标上
/// （图标改用 [`PRESSED_ICON_ALPHA`]）。hover 一律只改颜色、不改透明度，两者分工明确。
pub const PRESSED_OPACITY: f32 = 0.8;

/// 图标按下（active）时，`foreground` 的 alpha。
///
/// 图标三态刻意排成「按下最浅 < 普通 < hover 最深」：hover 是视觉上最实的状态，
/// 按下则立刻变淡，作为一种即时、可逆的"按下去"反馈。
/// 这里给 alpha 而不是整体 `opacity`——图标没有底色，叠 `opacity` 会在
/// 「按住后把鼠标移出图标」时因失去 hover、退回更浅的底色而双重变淡。
pub const PRESSED_ICON_ALPHA: f32 = 0.4;

/// 按实际底色选择链接色，黑胶页和评论页也沿用各自的背景。
pub(super) fn link_blue(background: Hsla) -> Hsla {
    rgb(if background.l < 0.5 {
        0x93b6f5
    } else {
        0x5975b2
    })
    .into()
}

/// 从与图标相同的资源目录读取并注册字体。
///
/// 必须早于任何文字测量与 `open_window`：`add_fonts` 之后首次布局才会用上新字体，
/// 之后再注册则还要 `cx.refresh_windows()` 才能重新排版已显示的窗口。
pub fn load_fonts(cx: &mut App) -> gpui::Result<()> {
    let fonts = ["font/dolphin.ttf", "font/dolphin_bold.ttf"]
        .into_iter()
        .map(|path| {
            cx.asset_source().load(path)?.ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("font missing: {path}"),
                )
                .into()
            })
        })
        .collect::<gpui::Result<Vec<_>>>()?;
    cx.text_system().add_fonts(fonts)
}

pub fn init(persistence: Persistence, cx: &mut App) {
    let preference = persistence.load_appearance().unwrap_or_else(|error| {
        log::warn!("读取外观设置失败：{error}");
        AppearancePreference::default()
    });
    cx.set_global(Appearance {
        preference,
        persistence,
    });
    cx.set_window_appearance(native_override(preference));
    apply(resolve_mode(preference, cx.window_appearance()), cx);
}

/// 窗口可能由托盘重新建立。每个窗口在显示前同步一次，并订阅自身的外观通知。
pub fn observe_window(window: &Window, cx: &mut App) {
    sync_system(window, cx);
    window
        .observe_window_appearance(|window, cx| sync_system(window, cx))
        .detach();
}

fn sync_system(window: &Window, cx: &mut App) {
    if preference(cx) == AppearancePreference::System {
        let mode = ThemeMode::from(window.appearance());
        if mode != Theme::global(cx).mode {
            apply(mode, cx);
        }
    }
}

pub(super) fn preference(cx: &App) -> AppearancePreference {
    cx.global::<Appearance>().preference
}

pub(super) fn set_preference(
    preference: AppearancePreference,
    cx: &mut App,
) -> std::io::Result<()> {
    let appearance = cx.global_mut::<Appearance>();
    appearance.preference = preference;
    let result = appearance.persistence.save_appearance(preference);

    // macOS 用同一外观绘制系统标题栏。清除覆盖后，读取当前系统外观。
    cx.set_window_appearance(native_override(preference));
    let mode = resolve_mode(preference, cx.window_appearance());
    if mode != Theme::global(cx).mode {
        apply(mode, cx);
    }
    result
}

fn native_override(preference: AppearancePreference) -> Option<WindowAppearance> {
    match preference {
        AppearancePreference::System => None,
        AppearancePreference::Light => Some(WindowAppearance::Light),
        AppearancePreference::Dark => Some(WindowAppearance::Dark),
    }
}

fn resolve_mode(preference: AppearancePreference, system: WindowAppearance) -> ThemeMode {
    native_override(preference).unwrap_or(system).into()
}

fn apply(mode: ThemeMode, cx: &mut App) {
    if mode != Theme::global(cx).mode {
        Theme::change(mode, None, cx);
    }
    let dark = mode.is_dark();
    let ink = Hsla::from(rgb(if dark { 0xedf0f7 } else { 0x283248 }));
    // Component 是主题来源；update 会同步颜色 token 和 Base 的主题投影。
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = rgb(if dark { 0x17181d } else { 0xf7f9fc }).into();
        colors.popover = rgb(if dark { 0x24262e } else { 0xfafafa }).into();
        colors.foreground = ink;
        colors.popover_foreground = ink;
        colors.secondary_foreground = ink.alpha(0.8);
        colors.muted_foreground = ink.alpha(if dark { 0.65 } else { 0.6 });
        colors.border = ink.alpha(if dark { 0.14 } else { 0.09 });
        colors.muted = ink.alpha(0.08);
        colors.accent = ink.alpha(if dark { 0.12 } else { 0.08 });
        colors.primary = rgb(0xfc3d49).into();
        colors.primary_foreground = rgb(if dark { 0x20141a } else { 0xffffff }).into();
        colors.selection = colors.primary.alpha(0.3);
        colors.progress_bar = colors.primary;
    });
    debug_assert_eq!(
        gpui_kit::base::Theme::global(cx).tokens.colors,
        Theme::global(cx).color_tokens(),
        "Component and Base themes must stay synchronized",
    );
}

#[cfg(test)]
mod tests {
    use super::{AppearancePreference, ThemeMode, WindowAppearance, resolve_mode};

    #[test]
    fn system_follows_window_appearance_and_manual_mode_takes_precedence() {
        use AppearancePreference::{Dark, Light, System};

        assert_eq!(
            resolve_mode(System, WindowAppearance::Light),
            ThemeMode::Light
        );
        assert_eq!(
            resolve_mode(System, WindowAppearance::VibrantDark),
            ThemeMode::Dark,
        );
        assert_eq!(
            resolve_mode(Light, WindowAppearance::Dark),
            ThemeMode::Light
        );
        assert_eq!(resolve_mode(Dark, WindowAppearance::Light), ThemeMode::Dark);
    }
}
