use super::{
    Locale, Page, Text, card, data_text, error_text, muted, palette::NavigatePage, row, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
    },
    *,
};
use std::path::PathBuf;
use vela_domain::{ProfileMigration, VelaError};

pub(super) fn choose_path(
    directory: bool,
    label: Text,
    locale: Locale,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, VelaError>> + use<> {
    let selection = cx.prompt_for_paths(PathPromptOptions {
        files: !directory,
        directories: directory,
        multiple: false,
        prompt: Some(t(locale, label).into()),
    });
    let picker_error = t(locale, Text::FilePickerFailed);
    async move {
        selection
            .await
            .map_err(|_| VelaError::CommandUnavailable)?
            .map(|paths| paths.and_then(|paths| paths.into_iter().next()))
            .map_err(|_| VelaError::Unavailable(picker_error.into()))
    }
}

pub(super) struct MigrationView {
    stores: AppStores,
    pending: bool,
    result: Option<Result<ProfileMigration, VelaError>>,
    _subscription: Subscription,
}

impl MigrationView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        Self {
            stores,
            pending: false,
            result: None,
            _subscription: subscription,
        }
    }

    fn import(&mut self, directory: bool, locale: Locale, cx: &mut Context<Self>) {
        let picker = directory.then(|| choose_path(true, Text::ChooseVergeFolder, locale, cx));
        let runtime = self.stores.runtime.clone();
        self.pending = true;
        self.result = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match picker {
                Some(picker) => match picker.await {
                    Ok(Some(path)) => Some(runtime.import_verge(Some(path)).await),
                    Ok(None) => None,
                    Err(error) => Some(Err(error)),
                },
                None => Some(runtime.import_verge(None).await),
            };
            let _ = view.update(cx, |view, cx| {
                view.pending = false;
                view.result = result;
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for MigrationView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let settings = &self.stores.settings.read(cx).snapshot;
        let disabled = self.pending || settings.mock || settings.busy;
        let mut panel = card(cx)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::ImportVerge)),
            )
            .child(muted(t(locale, Text::ImportVergeHint), cx))
            .child(
                row()
                    .child(
                        Button::new("import-verge-default")
                            .small()
                            .icon(IconName::Import)
                            .label(t(locale, Text::ImportDefaultFolder))
                            .disabled(disabled)
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.import(false, locale, cx)),
                            ),
                    )
                    .child(
                        Button::new("import-verge-directory")
                            .small()
                            .ghost()
                            .icon(IconName::FolderOpen)
                            .label(t(locale, Text::ChooseVergeFolder))
                            .disabled(disabled)
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.import(true, locale, cx)),
                            ),
                    ),
            );
        if self.pending {
            panel = panel.child(muted(t(locale, Text::Working), cx));
        }
        match &self.result {
            Some(Ok(report)) => {
                let statistics = [
                    (Text::ImportedProfiles, report.imported),
                    (Text::ExistingProfiles, report.existing),
                    (Text::SkippedProfiles, report.skipped),
                ];
                panel = panel.child(row().gap_4().children(statistics.into_iter().map(
                    |(label, count)| {
                        row()
                            .child(muted(t(locale, label), cx))
                            .child(data_text(count.to_string(), cx))
                    },
                )));
                if let Some(name) = &report.previous_active_name {
                    panel = panel.child(
                        row()
                            .child(muted(t(locale, Text::VergeActiveProfile), cx))
                            .child(name.clone()),
                    );
                }
                if report.extra_overrides > 0 {
                    panel = panel.child(muted(t(locale, Text::VergeExtraOverrides), cx));
                }
                if report.imported + report.existing > 0 {
                    panel = panel.child(
                        row().child(
                            Button::new("review-migrated-profiles")
                                .small()
                                .ghost()
                                .label(t(locale, Text::ReviewProfiles))
                                .on_click(|_, window, cx| {
                                    window
                                        .dispatch_action(Box::new(NavigatePage(Page::Profiles)), cx)
                                }),
                        ),
                    );
                }
            }
            Some(Err(error)) => panel = panel.child(error_text(error.to_string(), cx)),
            None => {}
        }
        panel
    }
}
