//! Native OS packaging icon and menu. Construct and poll only on the UI thread.
//! This icon never renders inside an application window.
use gale_domain::GaleError;
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayLabels<'a> {
    pub open: &'a str,
    pub dashboard: &'a str,
    pub proxy: &'a str,
    pub quit: &'a str,
}
pub enum TrayAction {
    OpenMain,
    Dashboard,
    ToggleProxy,
    Quit,
}

pub struct PlatformTray {
    icon: TrayIcon,
    _menu: Menu,
    open: MenuItem,
    dashboard: MenuItem,
    proxy: CheckMenuItem,
    quit: MenuItem,
}

impl PlatformTray {
    pub fn new(labels: TrayLabels<'_>) -> Result<Self, GaleError> {
        let open = MenuItem::new(labels.open, true, None);
        let dashboard = MenuItem::new(labels.dashboard, true, None);
        let proxy = CheckMenuItem::new(labels.proxy, true, false, None);
        let quit = MenuItem::new(labels.quit, true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &open,
            &dashboard,
            &PredefinedMenuItem::separator(),
            &proxy,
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
            quit,
        })
    }
    pub fn update(&self, labels: TrayLabels<'_>, enabled: bool, tooltip: &str) {
        self.open.set_text(labels.open);
        self.dashboard.set_text(labels.dashboard);
        self.proxy.set_text(labels.proxy);
        self.quit.set_text(labels.quit);
        self.proxy.set_checked(enabled);
        let _ = self.icon.set_tooltip(Some(tooltip));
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
            if event.id == *self.quit.id() {
                return Some(TrayAction::Quit);
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                return Some(TrayAction::OpenMain);
            }
        }
        None
    }
}
