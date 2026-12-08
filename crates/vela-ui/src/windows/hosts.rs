use super::{Text, card, column, muted, row, t, tabular_figures};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState, InputEvent},
    },
    *,
};
use vela_domain::{DiagnosticLevel, ProfileDocument, ProfileEdit, ProfileWorkspace};

pub(super) struct HostsView {
    stores: AppStores,
    workspace: Option<ProfileWorkspace>,
    draft: Option<Entity<EditorState>>,
    effective: Option<Entity<EditorState>>,
    busy: bool,
    notice: Option<Text>,
    message: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl HostsView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |view, _, cx| {
                let current = view
                    .workspace
                    .as_ref()
                    .map(|workspace| workspace.id.as_str());
                let selected = view.stores.profiles.read(cx).0.selected.as_deref();
                if current != selected && !view.dirty(cx) {
                    view.load(cx);
                }
            }),
        ];
        let mut view = Self {
            stores,
            workspace: None,
            draft: None,
            effective: None,
            busy: false,
            notice: None,
            message: None,
            _subscriptions: subscriptions,
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(id) = self.stores.profiles.read(cx).0.selected.clone() else {
            return;
        };
        self.busy = true;
        self.notice = None;
        self.message = None;
        let runtime = self.stores.runtime.clone();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.open_profile_editor(id.clone()).await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                if view.stores.profiles.read(cx).0.selected.as_deref() != Some(&id) {
                    view.load(cx);
                } else {
                    match result {
                        Ok(workspace) => {
                            view.workspace = Some(workspace);
                            view.draft = None;
                            view.effective = None;
                        }
                        Err(error) => view.message = Some(error.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dirty(&self, cx: &App) -> bool {
        self.workspace
            .as_ref()
            .zip(self.draft.as_ref())
            .is_some_and(|(workspace, draft)| {
                draft.read(cx).value().as_str() != workspace.documents[ProfileDocument::LocalHosts]
            })
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.dirty(cx) {
            return;
        }
        let Some((workspace, draft)) = self.workspace.as_ref().zip(self.draft.as_ref()) else {
            return;
        };
        let edit = ProfileEdit {
            id: workspace.id.clone(),
            document: ProfileDocument::LocalHosts,
            previous: workspace.documents[ProfileDocument::LocalHosts].clone(),
            source: draft.read(cx).value().to_string(),
        };
        let runtime = self.stores.runtime.clone();
        let saved_source = edit.source.clone();
        self.busy = true;
        self.message = None;
        self.notice = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.save_profile_document(edit).await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(result) => {
                        if let Some(hosts) = result.effective_hosts
                            && let Some(workspace) = &mut view.workspace
                        {
                            workspace.documents[ProfileDocument::LocalHosts] = saved_source;
                            workspace.effective_hosts = Some(hosts);
                            view.effective = None;
                            view.notice = Some(if result.reloaded {
                                Text::SavedAndReloaded
                            } else if result.validated_by_core {
                                Text::CoreValidated
                            } else {
                                Text::SavedWithoutCoreValidation
                            });
                        }
                        view.message = result
                            .diagnostics
                            .into_iter()
                            .find(|diagnostic| diagnostic.level != DiagnosticLevel::Info)
                            .map(|diagnostic| match diagnostic.position {
                                Some((line, column)) => {
                                    format!("{line}:{column} · {}", diagnostic.message)
                                }
                                None => diagnostic.message,
                            });
                    }
                    Err(error) => view.message = Some(error.to_string()),
                }
                if view.message.is_none()
                    && view.workspace.as_ref().is_some_and(|workspace| {
                        view.stores.profiles.read(cx).0.selected.as_deref() != Some(&workspace.id)
                    })
                {
                    view.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for HostsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let dirty = self.dirty(cx);
        let toolbar = row()
            .flex_none()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::LocalHosts)),
            )
            .child(
                row()
                    .child(
                        Button::new("hosts-reload")
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .tooltip(t(locale, Text::ReloadSource))
                            .accessibility_label(t(locale, Text::ReloadSource))
                            .disabled(self.busy || dirty)
                            .on_click(cx.listener(|view, _, _, cx| view.load(cx))),
                    )
                    .child(
                        Button::new("hosts-revert")
                            .small()
                            .ghost()
                            .icon(IconName::Undo)
                            .tooltip(t(locale, Text::RevertDocument))
                            .accessibility_label(t(locale, Text::RevertDocument))
                            .disabled(self.busy || !dirty)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.draft = None;
                                view.load(cx);
                            })),
                    )
                    .child(
                        Button::new("hosts-save")
                            .small()
                            .primary()
                            .label(t(locale, Text::Save))
                            .disabled(self.busy || !dirty)
                            .on_click(cx.listener(|view, _, _, cx| view.save(cx))),
                    ),
            );
        let mut content = card(cx)
            .size_full()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(toolbar)
            .child(muted(t(locale, Text::LocalHostsHint), cx).flex_none());
        if let Some(message) = &self.message {
            content = content.child(muted(message.clone(), cx).text_color(cx.theme().danger));
        } else if let Some(notice) = self.notice {
            content = content.child(
                muted(t(locale, notice), cx)
                    .id("hosts-saved")
                    .test_support(),
            );
        } else if self.busy {
            content = content.child(muted(t(locale, Text::Working), cx));
        }
        let Some(workspace) = &self.workspace else {
            return content;
        };
        let draft = match &self.draft {
            Some(draft) => draft,
            None => {
                let initial = workspace.documents[ProfileDocument::LocalHosts].clone();
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language("yaml")
                        .default_value(initial)
                });
                self._subscriptions.push(cx.subscribe(
                    &editor,
                    |view, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            view.message = None;
                            view.notice = None;
                            cx.notify();
                        }
                    },
                ));
                self.draft.insert(editor)
            }
        };
        let effective = workspace
            .effective_hosts
            .as_deref()
            .filter(|source| !source.is_empty())
            .map(|source| {
                self.effective
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            EditorState::new(window, cx)
                                .language("yaml")
                                .default_value(source.to_owned())
                        })
                    })
                    .clone()
            });
        let header = row()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::EffectiveHosts)),
            )
            .child(muted(workspace.name.clone(), cx).truncate());
        let preview = column()
            .gap_1()
            .min_h_0()
            .flex_1()
            .min_w_0()
            .child(header)
            .child(match effective {
                Some(editor) => div().flex_1().min_h_0().child(
                    Editor::new(&editor)
                        .h(relative(1.))
                        .small()
                        .font_features(tabular_figures())
                        .readonly(true)
                        .aria_label(t(locale, Text::EffectiveHosts)),
                ),
                None => muted(
                    t(
                        locale,
                        if workspace.effective_hosts.is_some() {
                            Text::NoHosts
                        } else {
                            Text::PreviewUnavailable
                        },
                    ),
                    cx,
                ),
            });
        content.child(
            row()
                .min_h_0()
                .flex_1()
                .items_stretch()
                .gap_3()
                .child(
                    div()
                        .id("hosts-source")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .child(
                            Editor::new(draft)
                                .h(relative(1.))
                                .small()
                                .font_features(tabular_figures())
                                .readonly(self.busy)
                                .aria_label(t(locale, Text::LocalHosts)),
                        ),
                )
                .child(preview),
        )
    }
}
