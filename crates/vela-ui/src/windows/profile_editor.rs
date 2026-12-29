use super::{Locale, Text, column, control, data_text, muted, row, t, tabular_figures};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{
            Editor, EditorState, InputEvent, Position, RangeDecoration, RangeDecorationCollection,
            RopeExt,
        },
    },
    *,
};
use vela_domain::{
    DiagnosticLevel, ProfileDiagnostic, ProfileDocument, ProfileEdit, ProfileSave, ProfileWorkspace,
};

actions!(vela, [SaveProfileDocument]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Base,
    Merge,
    Script,
    Effective,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Base, Self::Merge, Self::Script, Self::Effective];

    fn label(self) -> Text {
        match self {
            Self::Base => Text::ProfileYaml,
            Self::Merge => Text::MergeOverride,
            Self::Script => Text::ScriptOverride,
            Self::Effective => Text::EffectiveYaml,
        }
    }
}

struct Buffer {
    document: ProfileDocument,
    editor: Entity<EditorState>,
    decorations: RangeDecorationCollection,
    dirty: bool,
    _subscription: Subscription,
}

pub(super) struct ProfileEditorView {
    stores: AppStores,
    workspace: Option<ProfileWorkspace>,
    buffers: Vec<Buffer>,
    preview: Option<Entity<EditorState>>,
    tab: Tab,
    global: bool,
    started: bool,
    busy: bool,
    diagnostics_open: bool,
    diagnostics: Vec<ProfileDiagnostic>,
    error: Option<String>,
    notice: Option<Text>,
    _subscriptions: Vec<Subscription>,
}

impl ProfileEditorView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |view, _, cx| {
                if !view.started {
                    cx.notify();
                }
            }),
        ];
        Self {
            stores,
            workspace: None,
            buffers: Vec::new(),
            preview: None,
            tab: Tab::Base,
            global: false,
            started: false,
            busy: false,
            diagnostics_open: true,
            diagnostics: Vec::new(),
            error: None,
            notice: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn editing(&self, id: &str) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|workspace| workspace.id == id)
    }

    fn dirty(&self) -> bool {
        self.buffers.iter().any(|buffer| buffer.dirty)
    }

    pub(super) fn open(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy || self.editing(&id) {
            return;
        }
        if self.dirty() {
            self.notice = Some(Text::UnsavedProfile);
            cx.notify();
            return;
        }
        self.load(id, cx);
    }

    fn load(&mut self, id: String, cx: &mut Context<Self>) {
        self.started = true;
        self.busy = true;
        self.notice = None;
        self.error = None;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |view, cx| {
            let result = runtime.open_profile_editor(id).await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(mut workspace) => {
                        view.diagnostics = std::mem::take(&mut workspace.diagnostics);
                        view.workspace = Some(workspace);
                        view.buffers.clear();
                        view.preview = None;
                        view.tab = Tab::Base;
                        view.global = false;
                    }
                    Err(error) => view.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn current_document(&self) -> Option<ProfileDocument> {
        match (self.tab, self.global) {
            (Tab::Base, _) => Some(ProfileDocument::Base),
            (Tab::Merge, false) => Some(ProfileDocument::ProfileMerge),
            (Tab::Merge, true) => Some(ProfileDocument::GlobalMerge),
            (Tab::Script, false) => Some(ProfileDocument::ProfileScript),
            (Tab::Script, true) => Some(ProfileDocument::GlobalScript),
            (Tab::Effective, _) => None,
        }
    }

    fn buffer(
        &mut self,
        document: ProfileDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorState>> {
        if let Some(buffer) = self
            .buffers
            .iter()
            .find(|buffer| buffer.document == document)
        {
            return Some(buffer.editor.clone());
        }
        let source = self.workspace.as_ref()?.documents[document].clone();
        let buffer = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(if document.is_script() {
                    "javascript"
                } else {
                    "yaml"
                })
                .default_value(source)
        });
        let decorations = buffer.update(cx, |editor, cx| {
            editor.create_range_decorations_collection(Vec::new(), cx)
        });
        let subscription = cx.subscribe(&buffer, move |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(buffer) = view
                    .buffers
                    .iter_mut()
                    .find(|buffer| buffer.document == document)
                {
                    buffer.dirty = true;
                    buffer.decorations.clear(cx);
                }
                view.diagnostics
                    .retain(|entry| entry.document != Some(document));
                view.notice = None;
                view.error = None;
                cx.notify();
            }
        });
        self.buffers.push(Buffer {
            document,
            editor: buffer.clone(),
            decorations,
            dirty: false,
            _subscription: subscription,
        });
        self.mark_diagnostics(cx);
        Some(buffer)
    }

    fn mark_diagnostics(&self, cx: &mut App) {
        let error_color = cx.theme().danger;
        for buffer in &self.buffers {
            let editor = buffer.editor.read(cx);
            let text = editor.text();
            let decorations = self
                .diagnostics
                .iter()
                .filter(|entry| {
                    entry.document == Some(buffer.document) && entry.level == DiagnosticLevel::Error
                })
                .filter_map(|entry| {
                    let (line, column) = entry.position?;
                    let offset = text.position_to_offset(&position(line, column));
                    let end = text
                        .char_at(offset)
                        .map_or(offset, |target| offset + target.len_utf8());
                    let range = if offset == end {
                        let row = line.saturating_sub(1) as usize;
                        text.line_start_offset(row)..text.line_end_offset(row)
                    } else {
                        offset..end
                    };
                    Some(RangeDecoration::new(range).with_color(error_color))
                })
                .collect();
            buffer.decorations.set(decorations, cx);
        }
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(document) = self.current_document() else {
            return;
        };
        let Some(buffer) = self
            .buffers
            .iter_mut()
            .find(|buffer| buffer.document == document)
        else {
            return;
        };
        let Some(workspace) = &self.workspace else {
            return;
        };
        let source = buffer.editor.read(cx).value().to_string();
        if workspace.documents[document] == source {
            buffer.dirty = false;
            cx.notify();
            return;
        }
        let edit = ProfileEdit {
            id: workspace.id.clone(),
            document,
            previous: workspace.documents[document].clone(),
            source,
        };
        self.busy = true;
        self.notice = None;
        self.error = None;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |view, cx| {
            let result = runtime.save_profile_document(edit.clone()).await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(result) => view.saved(edit, result, cx),
                    Err(error) => {
                        view.error = Some(error.to_string());
                        view.diagnostics_open = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn saved(&mut self, edit: ProfileEdit, result: ProfileSave, cx: &mut Context<Self>) {
        self.diagnostics = result.diagnostics;
        if let Some(effective) = result.effective
            && let Some(workspace) = &mut self.workspace
        {
            workspace.documents[edit.document] = edit.source;
            workspace.effective = Some(effective);
            self.preview = None;
            if let Some(buffer) = self
                .buffers
                .iter_mut()
                .find(|buffer| buffer.document == edit.document)
            {
                buffer.dirty = false;
            }
            self.notice = Some(if result.reloaded {
                Text::SavedAndReloaded
            } else if result.validated_by_core {
                Text::CoreValidated
            } else {
                Text::SavedWithoutCoreValidation
            });
        } else {
            self.diagnostics_open = true;
        }
        self.mark_diagnostics(cx);
    }

    fn import_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.current_document() else {
            return;
        };
        let locale = self.stores.locale(cx);
        let chosen = super::migration::choose_path(false, Text::ImportDocument, locale, cx);
        let runtime = self.stores.runtime.clone();
        self.notice = None;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = match chosen.await {
                Ok(Some(path)) => Some(runtime.import_text(path).await),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                match result {
                    Some(Ok(text)) => {
                        if let Some(editor) = view.buffer(document, window, cx) {
                            editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
                        }
                        if let Some(buffer) = view
                            .buffers
                            .iter_mut()
                            .find(|buffer| buffer.document == document)
                        {
                            buffer.dirty = true;
                        }
                        view.notice = Some(Text::DocumentImported);
                        view.error = None;
                    }
                    Some(Err(error)) => view.error = Some(error.to_string()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_current(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = &self.workspace else {
            return;
        };
        let (content, extension) = if let Some(document) = self.current_document() {
            let source = self
                .buffers
                .iter()
                .find(|buffer| buffer.document == document)
                .map(|buffer| buffer.editor.read(cx).value().to_string())
                .unwrap_or_else(|| workspace.documents[document].clone());
            (source, if document.is_script() { "js" } else { "yaml" })
        } else if let Some(effective) = &workspace.effective {
            (effective.clone(), "yaml")
        } else {
            return;
        };
        let safe_name: String = workspace
            .name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let suggested = format!(
            "{}.{extension}",
            if safe_name.trim_matches('-').is_empty() {
                "vela-profile"
            } else {
                safe_name.trim_matches('-')
            }
        );
        let destination = cx.prompt_for_new_path(std::path::Path::new("."), Some(&suggested));
        let runtime = self.stores.runtime.clone();
        self.notice = None;
        self.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match destination.await {
                Ok(Ok(Some(path))) => Some(runtime.export_text(path, content).await),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => Some(Err(vela_domain::VelaError::Io(error.to_string()))),
                Err(_) => None,
            };
            let _ = view.update(cx, |view, cx| {
                match result {
                    Some(Ok(())) => view.notice = Some(Text::ProfileExported),
                    Some(Err(error)) => view.error = Some(error.to_string()),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self
            .current_document()
            .filter(|doc| *doc != ProfileDocument::Base)
        else {
            return;
        };
        if let Some(editor) = self.buffer(document, window, cx) {
            editor.update(cx, |editor, cx| editor.set_value(String::new(), window, cx));
        }
        if let Some(buffer) = self
            .buffers
            .iter_mut()
            .find(|buffer| buffer.document == document)
        {
            buffer.dirty = true;
            buffer.decorations.clear(cx);
        }
        self.diagnostics
            .retain(|entry| entry.document != Some(document));
        self.notice = Some(Text::TabCleared);
        self.error = None;
        cx.notify();
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.current_document() else {
            return;
        };
        let Some(workspace) = &self.workspace else {
            return;
        };
        if let Some(buffer) = self
            .buffers
            .iter_mut()
            .find(|buffer| buffer.document == document)
        {
            let source = workspace.documents[document].clone();
            buffer
                .editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            buffer.dirty = false;
            buffer.decorations.clear(cx);
        }
        self.diagnostics
            .retain(|entry| entry.document != Some(document));
        self.notice = None;
        self.error = None;
        cx.notify();
    }

    fn jump(
        &mut self,
        document: ProfileDocument,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.global = document.is_global();
        self.tab = if document == ProfileDocument::Base {
            Tab::Base
        } else if document.is_script() {
            Tab::Script
        } else {
            Tab::Merge
        };
        if let Some(buffer) = self.buffer(document, window, cx) {
            buffer.update(cx, |editor, cx| {
                editor.set_cursor_position(position(line, column), window, cx)
            });
        }
        cx.notify();
    }

    fn diagnostic_panel(&self, locale: Locale, cx: &mut Context<Self>) -> Div {
        let count = self.diagnostics.len() + usize::from(self.error.is_some());
        let has_errors = self.error.is_some()
            || self
                .diagnostics
                .iter()
                .any(|entry| entry.level == DiagnosticLevel::Error);
        let has_warnings = self
            .diagnostics
            .iter()
            .any(|entry| entry.level == DiagnosticLevel::Warning);
        let header_color = if has_errors {
            cx.theme().danger
        } else if has_warnings {
            cx.theme().warning
        } else {
            cx.theme().muted_foreground
        };
        let mut panel = column()
            .gap_0()
            .flex_none()
            .bg(cx.theme().tab_bar)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("profile-diagnostics")
                    .small()
                    .ghost()
                    .icon(if self.diagnostics_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .child(
                        data_text(format!("{} · {count}", t(locale, Text::Diagnostics)), cx)
                            .text_color(header_color),
                    )
                    .child(div().flex_1())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.diagnostics_open = !view.diagnostics_open;
                        cx.notify();
                    })),
            );
        if self.diagnostics_open && count > 0 {
            let mut entries = column()
                .id("profile-diagnostic-list")
                .gap_1()
                .px_3()
                .pb_2()
                .max_h(px(104.))
                .overflow_y_scroll();
            if let Some(error) = &self.error {
                entries = entries.child(
                    div()
                        .text_size(crate::tokens::text::BODY)
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                );
            }
            for (index, entry) in self.diagnostics.iter().enumerate() {
                let color = match entry.level {
                    DiagnosticLevel::Error => cx.theme().danger,
                    DiagnosticLevel::Warning => cx.theme().warning,
                    DiagnosticLevel::Info => cx.theme().muted_foreground,
                };
                let message = entry.message.clone();
                entries = entries.child(
                    if let (Some(document), Some((line, column))) = (entry.document, entry.position)
                    {
                        Button::new(("profile-diagnostic", index))
                            .small()
                            .ghost()
                            .child(
                                row()
                                    .w_full()
                                    .min_w_0()
                                    .gap_2()
                                    .child(
                                        data_text(format!("{line}:{column}"), cx)
                                            .w(px(56.))
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_color(color),
                                    )
                                    .child(
                                        data_text(message, cx)
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(color),
                                    ),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.jump(document, line, column, window, cx)
                            }))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(crate::tokens::text::COMPACT)
                            .text_color(color)
                            .child(message)
                            .into_any_element()
                    },
                );
            }
            panel = panel.child(entries);
        }
        panel
    }
}

fn position(line: u32, column: u32) -> Position {
    Position::new(line.saturating_sub(1), column.saturating_sub(1))
}

impl Render for ProfileEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        if !self.started {
            let profiles = &self.stores.profiles.read(cx).0;
            if let Some(id) = profiles
                .selected
                .clone()
                .or_else(|| profiles.profiles.first().map(|profile| profile.id.clone()))
            {
                self.started = true;
                let view = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |view, cx| view.open(id, cx));
                });
            }
        }
        let mut panel = column()
            .id("profile-editor")
            .gap_0()
            .size_full()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .rounded(px(9.))
            .overflow_hidden();
        let Some(workspace) = &self.workspace else {
            return panel.child(
                div().p_4().child(muted(
                    self.error
                        .as_deref()
                        .unwrap_or_else(|| {
                            t(
                                locale,
                                if self.busy {
                                    Text::Working
                                } else {
                                    Text::SelectProfileToEdit
                                },
                            )
                        })
                        .to_owned(),
                    cx,
                )),
            );
        };
        let document = self.current_document();
        let dirty = document.is_some_and(|document| {
            self.buffers
                .iter()
                .any(|buffer| buffer.document == document && buffer.dirty)
        });
        let workspace_id = workspace.id.clone();
        let mut toolbar = row()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_1p5()
            .bg(cx.theme().tab_bar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::tokens::text::SECTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(workspace.name.clone()),
            );
        if let Some(notice) = self.notice {
            toolbar = toolbar.child(
                div()
                    .max_w(px(200.))
                    .min_w_0()
                    .whitespace_nowrap()
                    .truncate()
                    .text_size(crate::tokens::text::COMPACT)
                    .text_color(cx.theme().muted_foreground)
                    .child(t(locale, notice)),
            );
        }
        let can_clear = document.is_some_and(|doc| doc != ProfileDocument::Base);
        toolbar = toolbar
            .child(
                Button::new("editor-import-document")
                    .small()
                    .ghost()
                    .icon(IconName::Download)
                    .tooltip(t(locale, Text::ImportDocument))
                    .accessibility_label(t(locale, Text::ImportDocument))
                    .disabled(self.busy || document.is_none())
                    .on_click(cx.listener(|view, _, window, cx| view.import_current(window, cx))),
            )
            .child(
                Button::new("editor-export-document")
                    .small()
                    .ghost()
                    .icon(IconName::Upload)
                    .tooltip(t(locale, Text::ExportDocument))
                    .accessibility_label(t(locale, Text::ExportDocument))
                    .disabled(self.busy || (document.is_none() && workspace.effective.is_none()))
                    .on_click(cx.listener(|view, _, _, cx| view.export_current(cx))),
            )
            .child(
                Button::new("editor-clear-document")
                    .small()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip(t(locale, Text::ClearTab))
                    .accessibility_label(t(locale, Text::ClearTab))
                    .disabled(self.busy || !can_clear)
                    .on_click(cx.listener(|view, _, window, cx| view.clear_current(window, cx))),
            )
            .child(
                Button::new("editor-reload-source")
                    .small()
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip(t(locale, Text::ReloadSource))
                    .disabled(self.busy || self.dirty())
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.load(workspace_id.clone(), cx)),
                    ),
            )
            .child(
                Button::new("editor-revert")
                    .small()
                    .ghost()
                    .icon(IconName::Undo)
                    .tooltip(t(locale, Text::RevertDocument))
                    .disabled(self.busy || !dirty)
                    .on_click(cx.listener(|view, _, window, cx| view.revert(window, cx))),
            )
            .child(
                Button::new("editor-save")
                    .small()
                    .primary()
                    .icon(IconName::Save)
                    .tooltip(t(locale, Text::Save))
                    .accessibility_label(t(locale, Text::Save))
                    .disabled(self.busy || !dirty)
                    .on_click(cx.listener(|view, _, _, cx| view.save(cx))),
            );
        panel = panel.child(toolbar);
        let mut tabs = row()
            .flex_wrap()
            .gap_0()
            .px_1()
            .pb_1()
            .bg(cx.theme().tab_bar)
            .border_b_1()
            .border_color(cx.theme().border);
        for (index, tab) in Tab::ALL.into_iter().enumerate() {
            let selected = self.tab == tab;
            let edited = self.buffers.iter().any(|buffer| {
                buffer.dirty
                    && match tab {
                        Tab::Base => buffer.document == ProfileDocument::Base,
                        Tab::Merge => matches!(
                            buffer.document,
                            ProfileDocument::GlobalMerge | ProfileDocument::ProfileMerge
                        ),
                        Tab::Script => buffer.document.is_script(),
                        Tab::Effective => false,
                    }
            });
            let label = if edited {
                format!("{} •", t(locale, tab.label()))
            } else {
                t(locale, tab.label()).into()
            };
            tabs = tabs.child(
                Button::new(("profile-editor-tab", index))
                    .small()
                    .text_size(crate::tokens::text::COMPACT)
                    .label(label)
                    .selected(selected)
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(tabs);
        if matches!(self.tab, Tab::Merge | Tab::Script) {
            let mut scopes = row().px_2().py_1().gap_1();
            for (id, global, label) in [
                ("editor-scope-profile", false, Text::ProfileScope),
                ("editor-scope-global", true, Text::GlobalScope),
            ] {
                let selected = self.global == global;
                scopes = scopes.child(
                    Button::new(id)
                        .small()
                        .text_size(crate::tokens::text::COMPACT)
                        .label(t(locale, label))
                        .selected(selected)
                        .custom(control(cx, selected, cx.theme().accent_foreground))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.global = global;
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(scopes);
        }
        let editor = if let Some(document) = document {
            self.buffer(document, window, cx)
        } else {
            workspace.effective.as_ref().map(|source| {
                self.preview
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            EditorState::new(window, cx)
                                .language("yaml")
                                .default_value(source.clone())
                        })
                    })
                    .clone()
            })
        };
        panel = panel.child(
            div()
                .id("profile-source")
                .flex_1()
                .min_h_0()
                .test_support()
                .child(if let Some(editor) = editor {
                    Editor::new(&editor)
                        .h(relative(1.))
                        .font_features(tabular_figures())
                        .bordered(false)
                        .readonly(document.is_none() || self.busy)
                        .aria_label(t(locale, self.tab.label()))
                        .into_any_element()
                } else {
                    muted(t(locale, Text::PreviewUnavailable), cx)
                        .p_3()
                        .into_any_element()
                }),
        );
        panel.child(self.diagnostic_panel(locale, cx))
    }
}
