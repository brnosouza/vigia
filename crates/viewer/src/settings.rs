use super::*;
use catalog::Language::*;
use catalog::Sensitivity::*;

pub(super) fn apply(settings: Settings, cx: &mut App) {
    let locale = match settings.language {
        English => "en",
        Portuguese => "pt-BR",
        System => {
            let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .filter_map(|key| std::env::var(key).ok())
                .find(|v| !v.is_empty());
            // Finder-launched applications commonly have no LANG.
            #[cfg(target_os = "macos")]
            let locale = locale.or_else(sys_locale::get_locale);
            language(locale.as_deref().unwrap_or_default().trim())
        }
    };
    gpui_component::set_locale(locale);
    Theme::change(
        if settings.light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
}

impl Viewer {
    pub(super) fn settings_menu(&self, draft: Settings, cx: &mut Context<Self>) -> Div {
        let mut options = panel(cx).w_full().max_w(px(560.)).gap_5();
        let lang = |language| Settings { language, ..draft };
        let theme = |light| Settings { light, ..draft };
        let motion = |motion| Settings { motion, ..draft };
        let sensitivity = |sensitivity| Settings {
            sensitivity,
            ..draft
        };
        for (title, choices) in [
            (
                "Language",
                &[
                    ("System", lang(System)),
                    ("English", lang(English)),
                    ("Português (Brasil)", lang(Portuguese)),
                ][..],
            ),
            (
                "Theme",
                &[("Dark", theme(false)), ("Light", theme(true))][..],
            ),
            (
                "Motion detection when opening a feed",
                &[("Off", motion(false)), ("On", motion(true))][..],
            ),
            (
                "Motion sensitivity",
                &[
                    ("Low", sensitivity(Low)),
                    ("Medium", sensitivity(Medium)),
                    ("High", sensitivity(High)),
                ][..],
            ),
        ] {
            let mut buttons = row().flex_wrap().gap_2();
            for &(label, value) in choices {
                buttons = buttons.child(
                    Button::new(label)
                        .label(tr(label))
                        .when(draft == value, |b| b.primary())
                        .disabled(self.busy)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.draft = Some(value);
                            cx.notify()
                        })),
                );
            }
            options = options.child(column().gap_2().child(tr(title)).child(buttons));
        }
        options.child(
            row()
                .justify_between()
                .flex_wrap()
                .child(
                    Button::new("defaults")
                        .label(tr("Restore defaults"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.draft = Some(Settings::default());
                            cx.notify()
                        })),
                )
                .child(
                    row()
                        .child(
                            Button::new("cancel")
                                .label(tr("Cancel"))
                                .disabled(self.busy)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.message.clear();
                                    s.draft = None;
                                    cx.notify()
                                })),
                        )
                        .child(
                            Button::new("save")
                                .primary()
                                .label(tr("Save settings"))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.job(
                                        cx,
                                        move || draft.save(),
                                        move |s, (), cx| {
                                            s.settings = draft;
                                            s.draft = None;
                                            apply(draft, cx);
                                        },
                                    );
                                })),
                        ),
                ),
        )
    }
}
