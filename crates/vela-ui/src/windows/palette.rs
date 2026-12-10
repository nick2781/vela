use super::profile_editor::SaveProfileDocument;
use super::{
    MainWindow, Page, muted, open_about, open_dashboard, open_shortcuts, open_update_check,
};
use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
};
use gpui_kit::{
    assets::IconName,
    component::{
        WindowExt,
        command::{Command, CommandItem, CommandState},
    },
    *,
};
use std::rc::Rc;
use vela_domain::{AppCommand, OutboundMode};

actions!(vela, [OpenPalette, OpenConnectivityTool, OpenShortcuts]);

#[derive(Action, Clone, PartialEq)]
#[action(namespace = vela, no_json)]
pub(super) struct NavigatePage(pub(super) Page);

struct ShortcutWindow(AnyWindowHandle, WeakEntity<MainWindow>);
impl Global for ShortcutWindow {}

pub fn install_shortcuts(handle: AnyWindowHandle, main: &Entity<MainWindow>, cx: &mut App) {
    let installed = cx.has_global::<ShortcutWindow>();
    cx.set_global(ShortcutWindow(handle, main.downgrade()));
    if installed {
        return;
    }
    let (show, pages) = if cfg!(target_os = "macos") {
        (
            "cmd-k",
            [
                "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
            ],
        )
    } else {
        (
            "ctrl-k",
            [
                "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
                "ctrl-9",
            ],
        )
    };
    cx.bind_keys(
        std::iter::once(KeyBinding::new(show, OpenPalette, None)).chain(
            pages
                .into_iter()
                .zip(Page::ALL)
                .map(|(key, page)| KeyBinding::new(key, NavigatePage(page), None)),
        ),
    );
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveProfileDocument,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-/"
            } else {
                "ctrl-/"
            },
            OpenShortcuts,
            None,
        ),
    ]);
    cx.on_action(|_: &OpenPalette, cx| {
        if let Some(active) = crate::stores::active_window(cx).or_else(|| cx.active_window()) {
            cx.defer(move |cx| {
                let _ = active.update(cx, |_, window, cx| open(window, cx));
            });
        }
    });
    cx.on_action(|_: &OpenShortcuts, cx| {
        if let Some(active) = crate::stores::active_window(cx).or_else(|| cx.active_window()) {
            cx.defer(move |cx| {
                let _ = active.update(cx, |_, window, cx| open_shortcuts(window, cx));
            });
        }
    });
    cx.on_action(|_: &SaveProfileDocument, cx| {
        let ShortcutWindow(handle, ref main) = *cx.global::<ShortcutWindow>();
        let main = main.clone();
        if cx
            .active_window()
            .is_some_and(|active| active.window_id() == handle.window_id())
        {
            let _ = main.update(cx, |main, cx| main.save_profile(cx));
        }
    });
    cx.on_action(|_: &OpenConnectivityTool, cx| {
        let ShortcutWindow(handle, ref main) = *cx.global::<ShortcutWindow>();
        let main = main.clone();
        let _ = main.update(cx, |main, cx| main.open_connectivity_tool(cx));
        if cx
            .active_window()
            .is_none_or(|active| active.window_id() != handle.window_id())
        {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    });
    cx.on_action(|action: &NavigatePage, cx| {
        let ShortcutWindow(handle, ref main) = *cx.global::<ShortcutWindow>();
        let main = main.clone();
        let _ = main.update(cx, |main, cx| {
            if main.page != action.0 {
                main.navigate(action.0, cx);
            }
        });
        if cx
            .active_window()
            .is_none_or(|active| active.window_id() != handle.window_id())
        {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
        }
    });
}

#[derive(Clone)]
enum Choice {
    Page(Page),
    Dashboard,
    Shortcuts,
    CheckForUpdates,
    AboutVela,
    SystemProxy,
    Tun,
    Runtime(AppCommand),
}

impl Choice {
    fn run(self, window: &mut Window, cx: &mut App) {
        let stores = cx.global::<AppStores>().clone();
        let settings = &stores.settings.read(cx).snapshot;
        let command = match self {
            Self::Page(page) => {
                window.dispatch_action(Box::new(NavigatePage(page)), cx);
                return;
            }
            Self::Dashboard => {
                open_dashboard(cx);
                return;
            }
            Self::Shortcuts => {
                open_shortcuts(window, cx);
                return;
            }
            Self::CheckForUpdates => {
                open_update_check(window, cx);
                return;
            }
            Self::AboutVela => {
                open_about(window, cx);
                return;
            }
            Self::SystemProxy => AppCommand::SetSystemProxy(!settings.system_proxy),
            Self::Tun => AppCommand::SetTun(!settings.tun),
            Self::Runtime(command) => command,
        };
        stores.send(command, cx);
    }
}

struct Entry {
    label: String,
    search: String,
    icon: IconName,
    choice: Choice,
    checked: bool,
}

impl Entry {
    fn new(locale: Locale, labels: &[Text], icon: IconName, choice: Choice) -> Self {
        let label = labels
            .iter()
            .map(|&key| t(locale, key))
            .collect::<Vec<_>>()
            .join(" · ");
        let search = labels
            .iter()
            .flat_map(|&key| [t(Locale::En, key), t(Locale::ZhCn, key)])
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        Self {
            label,
            search,
            icon,
            choice,
            checked: false,
        }
    }

    fn detail(mut self, name: &str) -> Self {
        self.label.push_str(" · ");
        self.label.push_str(name);
        self.search.push(' ');
        self.search.push_str(&name.to_lowercase());
        self
    }

    fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

fn entries(stores: &AppStores, locale: Locale, cx: &App) -> Vec<Entry> {
    let settings = &stores.settings.read(cx).snapshot;
    let profiles = &stores.profiles.read(cx).0;
    let proxies = &stores.proxies.read(cx).0;
    let mut entries: Vec<_> = Page::ALL
        .into_iter()
        .map(|page| Entry::new(locale, &[page.label()], page.icon(), Choice::Page(page)))
        .collect();
    entries.extend([
        Entry::new(
            locale,
            &[Text::Dashboard],
            IconName::Gauge,
            Choice::Dashboard,
        ),
        Entry::new(
            locale,
            &[Text::KeyboardShortcuts],
            IconName::Command,
            Choice::Shortcuts,
        )
        .detail(if cfg!(target_os = "macos") {
            "⌘/"
        } else {
            "Ctrl+/"
        }),
        Entry::new(
            locale,
            &[Text::CheckForUpdates],
            IconName::RefreshCw,
            Choice::CheckForUpdates,
        ),
        Entry::new(
            locale,
            &[Text::AboutVela],
            IconName::Info,
            Choice::AboutVela,
        ),
        Entry::new(
            locale,
            &[Text::SystemProxy],
            IconName::Globe,
            Choice::SystemProxy,
        )
        .checked(settings.system_proxy),
    ]);
    if settings.can_toggle_tun() {
        entries.push(
            Entry::new(locale, &[Text::Tun], IconName::Shield, Choice::Tun)
                .detail("TUN")
                .checked(settings.tun),
        );
    }
    for (mode, label) in [
        (OutboundMode::Direct, Text::Direct),
        (OutboundMode::Rule, Text::RuleMode),
        (OutboundMode::Global, Text::Global),
    ] {
        entries.push(
            Entry::new(
                locale,
                &[Text::OutboundMode, label],
                IconName::Route,
                Choice::Runtime(AppCommand::SetMode(mode)),
            )
            .checked(settings.mode == mode),
        );
    }
    for profile in &profiles.profiles {
        entries.push(
            Entry::new(
                locale,
                &[Text::Activate, Text::Profile],
                IconName::FileSliders,
                Choice::Runtime(AppCommand::ActivateProfile {
                    id: profile.id.clone(),
                }),
            )
            .detail(&profile.name)
            .checked(profiles.selected.as_ref() == Some(&profile.id)),
        );
        if profile.refreshable {
            entries.push(
                Entry::new(
                    locale,
                    &[Text::Refresh, Text::Profile],
                    IconName::RefreshCw,
                    Choice::Runtime(AppCommand::RefreshProfile {
                        id: profile.id.clone(),
                    }),
                )
                .detail(&profile.name),
            );
        }
    }
    for group in &proxies.groups {
        for node in &group.nodes {
            entries.push(
                Entry::new(
                    locale,
                    &[Text::Policy],
                    IconName::Waypoints,
                    Choice::Runtime(AppCommand::SelectProxy {
                        group: group.name.clone(),
                        node: node.name.clone(),
                    }),
                )
                .detail(&group.name)
                .detail(&node.name)
                .checked(group.selected == node.name),
            );
        }
    }
    entries
}

fn score(search: &str, words: &[&str]) -> Option<usize> {
    words.iter().try_fold(0, |total, word| {
        if let Some(position) = search.find(word) {
            return Some(total + position.min(99));
        }
        // Match ordered characters within a word as well as exact substrings.
        let matched = search.split_whitespace().any(|token| {
            let mut target = token.chars();
            word.chars()
                .all(|character| target.any(|candidate| candidate == character))
        });
        matched.then_some(total + 100)
    })
}

pub(super) fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let stores = cx.global::<AppStores>();
    let locale = stores.locale(cx);
    let entries = Rc::new(entries(stores, locale, cx));
    let state = cx.new(|cx| CommandState::new(window, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        let query = state.read(cx).query(cx).to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let mut matches: Vec<_> = entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| Some((score(&entry.search, &words)?, index)))
            .collect();
        matches.sort_unstable();
        // Limit layout work even when a subscription contains thousands of nodes.
        matches.truncate(64);
        let items = matches.iter().map(|&(_, index)| {
            let entry = &entries[index];
            CommandItem::new()
                .label(entry.label.clone())
                .icon(entry.icon)
                .checked(entry.checked)
        });
        let choices = entries.clone();
        let command_state = state.downgrade();
        let palette = Command::new(&state)
            .bordered(false)
            .filterable(false)
            .placeholder(t(locale, Text::SearchCommands))
            .items(items)
            .empty(move |_, _, cx| muted(t(locale, Text::NoMatchingCommands), cx).p_3())
            .on_query(|_, window, _| window.refresh())
            .on_confirm(move |path, window, cx| {
                // A key event can arrive before the new search results are painted.
                let Some(state) = command_state.upgrade() else {
                    return;
                };
                if state.read(cx).query(cx).to_lowercase() != query {
                    return;
                }
                if let Some(&(_, index)) = matches.get(path.row) {
                    let choice = choices[index].choice.clone();
                    window.close_dialog(cx);
                    choice.run(window, cx);
                }
            });
        dialog
            .w(px(520.))
            .close_button(false)
            .title(t(locale, Text::CommandPalette))
            .child(palette)
    });
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn matches_bilingual_and_abbreviated_search_terms() {
        assert!(score("outbound mode global 全局", &["全局"]).is_some());
        assert!(score("policy node hk-01", &["pcy", "hk01"]).is_some());
        assert_eq!(score("policy node hk-01", &["pcy", "jp"]), None);
        assert!(score("policy", &["pol"]) < score("policy", &["pcy"]));
    }
}
