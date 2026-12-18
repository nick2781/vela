//! Native OS packaging icon and menu. Construct and poll only on the UI thread.
//! This icon never renders inside an application window.
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
    accelerator::{Accelerator, Code, Modifiers},
};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use vela_domain::{OutboundMode, ProfileSnapshot, ProxyGroup, TrafficRank, VelaError};

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod status_item;

pub struct TrayLabels<'a> {
    pub open: &'a str,
    pub settings: &'a str,
    pub dashboard: &'a str,
    pub proxy: &'a str,
    pub tun: &'a str,
    pub capture: &'a str,
    pub shell: &'a str,
    pub mode: &'a str,
    pub direct: &'a str,
    pub rule: &'a str,
    pub global: &'a str,
    pub refresh: &'a str,
    pub policies: &'a str,
    pub profiles: &'a str,
    pub processes: &'a str,
    pub quit: &'a str,
}
pub enum TrayAction {
    OpenMain,
    OpenUpdate,
    Settings,
    Dashboard,
    ShowProcess(String),
    ToggleProxy,
    ToggleTun,
    ToggleCapture,
    CopyShellProxy,
    SelectMode(OutboundMode),
    RefreshProfile,
    ActivateProfile(String),
    SelectNode { group: String, node: String },
    Quit,
}

pub struct PlatformTray {
    icon: TrayIcon,
    #[cfg(target_os = "macos")]
    status_appearance: Option<status_item::Appearance>,
    menu: Menu,
    update_item: MenuItem,
    update_separator: PredefinedMenuItem,
    update_visible: bool,
    update_ready: bool,
    open: MenuItem,
    settings: MenuItem,
    dashboard: MenuItem,
    proxy: CheckMenuItem,
    tun: CheckMenuItem,
    capture: CheckMenuItem,
    shell: MenuItem,
    mode: Submenu,
    modes: [CheckMenuItem; 3],
    refresh: MenuItem,
    policies: Submenu,
    policy_menus: Vec<PolicyMenu>,
    profiles: Submenu,
    profile_items: Vec<(String, CheckMenuItem)>,
    processes: Submenu,
    process_items: Vec<(String, MenuItem)>,
    quit: MenuItem,
}

struct PolicyMenu {
    name: String,
    submenu: Submenu,
    nodes: Vec<(String, CheckMenuItem)>,
}

impl PlatformTray {
    pub fn new(labels: TrayLabels<'_>) -> Result<Self, VelaError> {
        let primary = if cfg!(target_os = "macos") {
            Modifiers::SUPER
        } else {
            Modifiers::CONTROL
        };
        let primary_shift = primary | Modifiers::SHIFT;
        let open = MenuItem::new(
            labels.open,
            true,
            Some(Accelerator::new(Some(primary), Code::KeyO)),
        );
        let settings = MenuItem::new(
            labels.settings,
            true,
            Some(Accelerator::new(Some(primary), Code::Comma)),
        );
        let dashboard = MenuItem::new(
            labels.dashboard,
            true,
            Some(Accelerator::new(Some(primary_shift), Code::KeyD)),
        );
        let proxy = CheckMenuItem::new(
            labels.proxy,
            true,
            false,
            Some(Accelerator::new(Some(primary_shift), Code::KeyP)),
        );
        let tun = CheckMenuItem::new(
            labels.tun,
            false,
            false,
            Some(Accelerator::new(Some(primary_shift), Code::KeyT)),
        );
        let capture = CheckMenuItem::new(
            labels.capture,
            true,
            false,
            Some(Accelerator::new(Some(primary_shift), Code::KeyC)),
        );
        let shell = MenuItem::new(labels.shell, false, None);
        let modes = [labels.direct, labels.rule, labels.global]
            .map(|label| CheckMenuItem::new(label, true, false, None));
        let mode = Submenu::new(labels.mode, true);
        let refresh = MenuItem::new(labels.refresh, false, None);
        let policies = Submenu::new(labels.policies, false);
        let profiles = Submenu::new(labels.profiles, false);
        let processes = Submenu::new(labels.processes, false);
        profiles
            .append(&refresh)
            .map_err(|_| VelaError::Unavailable("native tray profile menu failed".into()))?;
        let process_items = (0..4)
            .map(|_| (String::new(), MenuItem::new("", true, None)))
            .collect();
        mode.append_items(&[&modes[0], &modes[1], &modes[2]])
            .map_err(|_| VelaError::Unavailable("native tray mode menu failed".into()))?;
        let update_item = MenuItem::new("", false, None);
        let update_separator = PredefinedMenuItem::separator();
        let quit = MenuItem::new(
            labels.quit,
            true,
            Some(Accelerator::new(Some(primary), Code::KeyQ)),
        );
        let menu = Menu::new();
        menu.append_items(&[
            &open,
            &PredefinedMenuItem::separator(),
            &mode,
            &policies,
            &processes,
            &PredefinedMenuItem::separator(),
            &dashboard,
            &proxy,
            &tun,
            &capture,
            &shell,
            &PredefinedMenuItem::separator(),
            &profiles,
            &PredefinedMenuItem::separator(),
            &settings,
            &quit,
        ])
        .map_err(|_| VelaError::Unavailable("native tray menu failed".into()))?;
        let artwork = image::load_from_memory_with_format(
            include_bytes!("../../../assets/vela-tray.png"),
            image::ImageFormat::Png,
        )
        .map_err(|_| VelaError::Unavailable("tray icon artwork could not be decoded".into()))?
        .into_rgba8();
        let (width, height) = artwork.dimensions();
        let image = Icon::from_rgba(artwork.into_raw(), width, height)
            .map_err(|_| VelaError::Unavailable("tray icon failed".into()))?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_icon(image)
            .with_icon_as_template(cfg!(target_os = "macos"))
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .with_tooltip("Vela")
            .build()
            .map_err(|_| VelaError::Unavailable("native tray failed".into()))?;
        Ok(Self {
            #[cfg(target_os = "macos")]
            status_appearance: status_item::Appearance::new(&icon),
            icon,
            menu,
            update_item,
            update_separator,
            update_visible: false,
            update_ready: false,
            open,
            settings,
            dashboard,
            proxy,
            tun,
            capture,
            shell,
            mode,
            modes,
            refresh,
            policies,
            policy_menus: Vec::new(),
            profiles,
            profile_items: Vec::new(),
            processes,
            process_items,
            quit,
        })
    }
    pub fn update(
        &mut self,
        labels: TrayLabels<'_>,
        enabled: bool,
        tooltip: &str,
        mode: OutboundMode,
        rates: Option<(&str, &str)>,
    ) {
        self.open.set_text(labels.open);
        self.settings.set_text(labels.settings);
        self.dashboard.set_text(labels.dashboard);
        self.proxy.set_text(labels.proxy);
        self.quit.set_text(labels.quit);
        self.proxy.set_checked(enabled);
        let _ = self.icon.set_tooltip(Some(tooltip));
        #[cfg(target_os = "macos")]
        if let Some(appearance) = &mut self.status_appearance {
            appearance.update(&self.icon, mode, rates, self.update_ready);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (mode, rates);
    }

    pub fn update_app_release(
        &mut self,
        label: Option<&str>,
        clickable: bool,
        badge_dot: bool,
    ) -> Result<(), VelaError> {
        self.update_ready = badge_dot;
        let error = |_| VelaError::Unavailable("native tray update menu failed".into());
        match label {
            Some(text) => {
                self.update_item.set_text(text);
                self.update_item.set_enabled(clickable);
                if !self.update_visible {
                    self.menu.insert(&self.update_item, 0).map_err(error)?;
                    self.menu.insert(&self.update_separator, 1).map_err(error)?;
                    self.update_visible = true;
                }
            }
            None => {
                if self.update_visible {
                    let _ = self.menu.remove(&self.update_separator);
                    let _ = self.menu.remove(&self.update_item);
                    self.update_visible = false;
                }
            }
        }
        Ok(())
    }

    pub fn update_controls(
        &self,
        labels: TrayLabels<'_>,
        tun: bool,
        can_toggle_tun: bool,
        capture: bool,
        can_copy_shell: bool,
    ) {
        self.tun.set_text(labels.tun);
        self.tun.set_checked(tun);
        self.tun.set_enabled(can_toggle_tun);
        self.capture.set_text(labels.capture);
        self.capture.set_checked(capture);
        self.shell.set_text(labels.shell);
        self.shell.set_enabled(can_copy_shell);
        #[cfg(target_os = "macos")]
        status_item::set_proxy_active(&self.icon, self.proxy.is_checked() || tun);
    }

    #[cfg(target_os = "macos")]
    pub fn shows_status(&self, rates: Option<(&str, &str)>, mode: OutboundMode) -> bool {
        self.status_appearance
            .as_ref()
            .is_some_and(|appearance| appearance.shows(&self.icon, mode, rates, self.update_ready))
            && status_item::shows_proxy_activity(
                &self.icon,
                self.proxy.is_checked() || self.tun.is_checked(),
            )
    }

    #[cfg(not(target_os = "macos"))]
    pub fn shows_status(&self, _: Option<(&str, &str)>, _: OutboundMode) -> bool {
        false
    }

    pub fn update_profiles(
        &mut self,
        label: &str,
        snapshot: &ProfileSnapshot,
        can_activate: bool,
    ) -> Result<(), VelaError> {
        let chosen = snapshot
            .profiles
            .iter()
            .find(|p| snapshot.selected.as_ref() == Some(&p.id));
        self.profiles.set_text(chosen.map_or_else(
            || label.to_owned(),
            |profile| format!("{label} · {}", compact(&profile.name)),
        ));
        self.profiles.set_enabled(!snapshot.profiles.is_empty());
        let error = |_| VelaError::Unavailable("native profile menu could not be updated".into());
        if self.profile_items.len() != snapshot.profiles.len()
            || self
                .profile_items
                .iter()
                .zip(&snapshot.profiles)
                .any(|((id, _), profile)| *id != profile.id)
        {
            while let Some((_, item)) = self.profile_items.last() {
                self.profiles.remove(item).map_err(error)?;
                self.profile_items.pop();
            }
            for profile in &snapshot.profiles {
                let item = CheckMenuItem::new(compact(&profile.name), false, false, None);
                self.profiles
                    .insert(&item, self.profile_items.len())
                    .map_err(error)?;
                self.profile_items.push((profile.id.clone(), item));
            }
        }
        for ((_, item), profile) in self.profile_items.iter().zip(&snapshot.profiles) {
            item.set_text(compact(&profile.name));
            let selected = snapshot.selected.as_ref() == Some(&profile.id);
            item.set_checked(selected);
            item.set_enabled(can_activate && !selected);
        }
        Ok(())
    }

    pub fn update_processes(
        &mut self,
        label: &str,
        unknown: &str,
        processes: &[TrafficRank],
    ) -> Result<(), VelaError> {
        self.processes.set_text(label);
        self.processes.set_enabled(!processes.is_empty());
        let visible = processes.len().min(self.process_items.len());
        let existing = self.processes.items().len();
        let error = |_| VelaError::Unavailable("native process menu could not be updated".into());
        for (_, item) in &self.process_items[visible.min(existing)..existing] {
            self.processes.remove(item).map_err(error)?;
        }
        for (_, item) in &self.process_items[existing.min(visible)..visible] {
            self.processes.append(item).map_err(error)?;
        }
        for ((name, item), process) in self.process_items.iter_mut().zip(processes) {
            name.clone_from(&process.name);
            let label = if name.is_empty() { unknown } else { name };
            item.set_text(format!("{} · {}", compact(label), process.connections));
        }
        Ok(())
    }
    pub fn update_routing(
        &self,
        labels: TrayLabels<'_>,
        mode: OutboundMode,
        connected: bool,
        refreshable: bool,
    ) {
        let current = match mode {
            OutboundMode::Direct => labels.direct,
            OutboundMode::Rule => labels.rule,
            OutboundMode::Global => labels.global,
        };
        self.mode.set_text(format!("{} · {current}", labels.mode));
        self.mode.set_enabled(connected);
        self.refresh.set_text(labels.refresh);
        self.refresh.set_enabled(refreshable);
        for ((item, label), value) in self
            .modes
            .iter()
            .zip([labels.direct, labels.rule, labels.global])
            .zip([
                OutboundMode::Direct,
                OutboundMode::Rule,
                OutboundMode::Global,
            ])
        {
            item.set_text(label);
            item.set_checked(mode == value);
        }
    }
    pub fn update_policies(
        &mut self,
        label: &str,
        groups: &[ProxyGroup],
        connected: bool,
    ) -> Result<(), VelaError> {
        self.policies.set_text(label);
        self.policies.set_enabled(connected && !groups.is_empty());
        let same_nodes = groups.len() == self.policy_menus.len()
            && groups.iter().zip(&self.policy_menus).all(|(group, menu)| {
                group.name == menu.name
                    && group.nodes.len() == menu.nodes.len()
                    && group
                        .nodes
                        .iter()
                        .zip(&menu.nodes)
                        .all(|(node, (name, _))| node.name == *name)
            });
        let error = |_| VelaError::Unavailable("native policy menu could not be updated".into());
        if !same_nodes {
            while let Some(current) = self.policy_menus.last() {
                self.policies.remove(&current.submenu).map_err(error)?;
                self.policy_menus.pop();
            }
            for group in groups {
                let submenu = Submenu::new(&group.name, true);
                let mut nodes = Vec::with_capacity(group.nodes.len());
                for node in &group.nodes {
                    let item =
                        CheckMenuItem::new(&node.name, true, node.name == group.selected, None);
                    submenu.append(&item).map_err(error)?;
                    nodes.push((node.name.clone(), item));
                }
                self.policies.append(&submenu).map_err(error)?;
                self.policy_menus.push(PolicyMenu {
                    name: group.name.clone(),
                    submenu,
                    nodes,
                });
            }
        } else {
            for (group, menu) in groups.iter().zip(&self.policy_menus) {
                for (name, item) in &menu.nodes {
                    let selected = group.selected == *name;
                    if selected != item.is_checked() {
                        item.set_checked(selected);
                    }
                }
            }
        }
        for (group, menu) in groups.iter().zip(&self.policy_menus) {
            menu.submenu.set_text(if group.selected.is_empty() {
                compact(&group.name)
            } else {
                format!("{} · {}", compact(&group.name), compact(&group.selected))
            });
        }
        Ok(())
    }

    pub fn poll(&self) -> Option<TrayAction> {
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == *self.update_item.id() {
                return Some(TrayAction::OpenUpdate);
            }
            if event.id == *self.open.id() {
                return Some(TrayAction::OpenMain);
            }
            if event.id == *self.settings.id() {
                return Some(TrayAction::Settings);
            }
            if event.id == *self.dashboard.id() {
                return Some(TrayAction::Dashboard);
            }
            if let Some((process, _)) = self
                .process_items
                .iter()
                .find(|(_, item)| event.id == *item.id())
            {
                return Some(TrayAction::ShowProcess(process.clone()));
            }
            if event.id == *self.proxy.id() {
                return Some(TrayAction::ToggleProxy);
            }
            if event.id == *self.tun.id() {
                return Some(TrayAction::ToggleTun);
            }
            if event.id == *self.capture.id() {
                return Some(TrayAction::ToggleCapture);
            }
            if event.id == *self.shell.id() {
                return Some(TrayAction::CopyShellProxy);
            }
            if event.id == *self.refresh.id() {
                return Some(TrayAction::RefreshProfile);
            }
            if let Some((id, _)) = self
                .profile_items
                .iter()
                .find(|(_, item)| event.id == *item.id())
            {
                return Some(TrayAction::ActivateProfile(id.clone()));
            }
            for (item, mode) in self.modes.iter().zip([
                OutboundMode::Direct,
                OutboundMode::Rule,
                OutboundMode::Global,
            ]) {
                if event.id == *item.id() {
                    return Some(TrayAction::SelectMode(mode));
                }
            }
            for group in &self.policy_menus {
                if let Some((node, _)) = group.nodes.iter().find(|(_, item)| event.id == *item.id())
                {
                    return Some(TrayAction::SelectNode {
                        group: group.name.clone(),
                        node: node.clone(),
                    });
                }
            }
            if event.id == *self.quit.id() {
                return Some(TrayAction::Quit);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if !cfg!(target_os = "macos")
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                return Some(TrayAction::OpenMain);
            }
        }
        None
    }
}

fn compact(label: &str) -> String {
    let mut chars = label.chars().filter(|ch| !ch.is_control());
    let value: String = chars.by_ref().take(35).collect();
    if chars.next().is_some() {
        format!("{value}…")
    } else {
        value
    }
}
