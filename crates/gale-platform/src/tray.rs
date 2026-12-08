//! Native OS packaging icon and menu. Construct and poll only on the UI thread.
//! This icon never renders inside an application window.
use gale_domain::{GaleError, OutboundMode, ProxyGroup};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayLabels<'a> {
    pub open: &'a str,
    pub dashboard: &'a str,
    pub proxy: &'a str,
    pub mode: &'a str,
    pub direct: &'a str,
    pub rule: &'a str,
    pub global: &'a str,
    pub refresh: &'a str,
    pub policies: &'a str,
    pub quit: &'a str,
}
pub enum TrayAction {
    OpenMain,
    Dashboard,
    ToggleProxy,
    SelectMode(OutboundMode),
    RefreshProfile,
    SelectNode { group: String, node: String },
    Quit,
}

pub struct PlatformTray {
    icon: TrayIcon,
    _menu: Menu,
    open: MenuItem,
    dashboard: MenuItem,
    proxy: CheckMenuItem,
    mode: Submenu,
    modes: [CheckMenuItem; 3],
    refresh: MenuItem,
    policies: Submenu,
    policy_menus: Vec<PolicyMenu>,
    quit: MenuItem,
}

struct PolicyMenu {
    name: String,
    submenu: Submenu,
    nodes: Vec<(String, CheckMenuItem)>,
}

impl PlatformTray {
    pub fn new(labels: TrayLabels<'_>) -> Result<Self, GaleError> {
        let open = MenuItem::new(labels.open, true, None);
        let dashboard = MenuItem::new(labels.dashboard, true, None);
        let proxy = CheckMenuItem::new(labels.proxy, true, false, None);
        let modes = [labels.direct, labels.rule, labels.global]
            .map(|label| CheckMenuItem::new(label, true, false, None));
        let mode = Submenu::new(labels.mode, true);
        let refresh = MenuItem::new(labels.refresh, false, None);
        let policies = Submenu::new(labels.policies, false);
        mode.append_items(&[&modes[0], &modes[1], &modes[2]])
            .map_err(|_| GaleError::Unavailable("native tray mode menu failed".into()))?;
        let quit = MenuItem::new(labels.quit, true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &open,
            &dashboard,
            &PredefinedMenuItem::separator(),
            &proxy,
            &mode,
            &policies,
            &refresh,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|_| GaleError::Unavailable("native tray menu failed".into()))?;
        let mut rgba = vec![0_u8; 18 * 18 * 4];
        for (y, end) in [(4, 14), (8, 16), (12, 11)] {
            for yy in y..y + 2 {
                for x in 2..end {
                    let index = (yy * 18 + x) * 4;
                    rgba[index] = 60;
                    rgba[index + 1] = 125;
                    rgba[index + 2] = 220;
                    rgba[index + 3] = 255;
                }
            }
        }
        let image = Icon::from_rgba(rgba, 18, 18)
            .map_err(|_| GaleError::Unavailable("tray icon failed".into()))?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_icon(image)
            .with_icon_as_template(cfg!(target_os = "macos"))
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .with_tooltip("Gale")
            .build()
            .map_err(|_| GaleError::Unavailable("native tray failed".into()))?;
        Ok(Self {
            icon,
            _menu: menu,
            open,
            dashboard,
            proxy,
            mode,
            modes,
            refresh,
            policies,
            policy_menus: Vec::new(),
            quit,
        })
    }
    pub fn update(
        &self,
        labels: TrayLabels<'_>,
        enabled: bool,
        tooltip: &str,
        rate_title: Option<&str>,
    ) {
        self.open.set_text(labels.open);
        self.dashboard.set_text(labels.dashboard);
        self.proxy.set_text(labels.proxy);
        self.quit.set_text(labels.quit);
        self.proxy.set_checked(enabled);
        let _ = self.icon.set_tooltip(Some(tooltip));
        if cfg!(target_os = "macos") {
            self.icon.set_title(rate_title);
        }
    }
    pub fn update_routing(
        &self,
        labels: TrayLabels<'_>,
        mode: OutboundMode,
        connected: bool,
        refreshable: bool,
    ) {
        self.mode.set_text(labels.mode);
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
    ) -> Result<(), GaleError> {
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
        let error = |_| GaleError::Unavailable("native policy menu could not be updated".into());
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
        Ok(())
    }

    pub fn poll(&self) -> Option<TrayAction> {
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == *self.open.id() {
                return Some(TrayAction::OpenMain);
            }
            if event.id == *self.dashboard.id() {
                return Some(TrayAction::Dashboard);
            }
            if event.id == *self.proxy.id() {
                return Some(TrayAction::ToggleProxy);
            }
            if event.id == *self.refresh.id() {
                return Some(TrayAction::RefreshProfile);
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
