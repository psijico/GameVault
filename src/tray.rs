#[cfg_attr(not(windows), allow(dead_code))]
pub enum TrayAction {
    ShowWindow,
    Launched(String, Option<u32>),
    Quit,
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::{Arc, Mutex};

    use eframe::egui;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::TrayAction;
    use crate::core::launcher::launch_game;
    use crate::core::types::GameEntry;

    pub struct TrayManager {
        tray: TrayIcon,
        rx: Receiver<TrayAction>,
        launch_map: Arc<Mutex<HashMap<String, GameEntry>>>,
    }

    fn build_menu(games: &[GameEntry]) -> (Menu, HashMap<String, GameEntry>) {
        let menu = Menu::new();
        let show_item = MenuItem::with_id("gv:show", "Open GameVault", true, None);
        let _ = menu.append(&show_item);
        let _ = menu.append(&PredefinedMenuItem::separator());

        let mut candidates: Vec<&GameEntry> = games
            .iter()
            .filter(|g| !g.is_tool.unwrap_or(false) && !g.hidden.unwrap_or(false))
            .collect();
        candidates.sort_by(|a, b| {
            b.last_launched_at
                .unwrap_or(0)
                .cmp(&a.last_launched_at.unwrap_or(0))
                .then_with(|| b.is_favorite.cmp(&a.is_favorite))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });

        let mut map = HashMap::new();
        for g in candidates.into_iter().take(6) {
            let mut short = g.title.clone();
            if short.chars().count() > 28 {
                short = short.chars().take(26).collect::<String>() + "...";
            }
            let item = MenuItem::with_id(
                format!("gv:launch:{}", g.id),
                format!("Play {short}"),
                true,
                None,
            );
            let _ = menu.append(&item);
            map.insert(g.id.clone(), g.clone());
        }

        let _ = menu.append(&PredefinedMenuItem::separator());
        let quit_item = MenuItem::with_id("gv:quit", "Quit GameVault", true, None);
        let _ = menu.append(&quit_item);
        (menu, map)
    }

    impl TrayManager {
        pub fn new(
            ctx: egui::Context,
            games: &[GameEntry],
            icon_rgba: Option<(Vec<u8>, u32, u32)>,
        ) -> Option<Self> {
            let (tx, rx) = channel();
            let (menu, map) = build_menu(games);
            let launch_map = Arc::new(Mutex::new(map));

            let mut builder = TrayIconBuilder::new()
                .with_tooltip("GameVault")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false);

            if let Some((rgba, w, h)) = icon_rgba {
                if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
                    builder = builder.with_icon(icon);
                }
            }

            let tray = builder.build().ok()?;

            let tx_icon = tx.clone();
            let ctx_icon = ctx.clone();
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                let open = matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                );
                if open {
                    let _ = tx_icon.send(TrayAction::ShowWindow);
                    ctx_icon.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx_icon.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx_icon.request_repaint();
                }
            }));

            let tx_menu = tx;
            let ctx_menu = ctx;
            let lm = Arc::clone(&launch_map);
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let id = event.id().0.as_str();
                if id == "gv:show" {
                    let _ = tx_menu.send(TrayAction::ShowWindow);
                    ctx_menu.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx_menu.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx_menu.request_repaint();
                } else if id == "gv:quit" {
                    let _ = tx_menu.send(TrayAction::Quit);
                    ctx_menu.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx_menu.request_repaint();
                } else if let Some(gid) = id.strip_prefix("gv:launch:") {
                    let entry_opt = lm.lock().ok().and_then(|m| m.get(gid).cloned());
                    if let Some(entry) = entry_opt {
                        let res = launch_game(&entry);
                        if res.ok {
                            let is_vortex_loader = res
                                .method
                                .as_deref()
                                .map(|m| m.starts_with("vortex:"))
                                .unwrap_or(false);
                            let track_pid = if is_vortex_loader { None } else { res.pid };
                            let _ = tx_menu.send(TrayAction::Launched(gid.to_string(), track_pid));
                            ctx_menu.request_repaint();
                        }
                    }
                }
            })));

            Some(Self {
                tray,
                rx,
                launch_map,
            })
        }

        pub fn refresh_menu(&self, games: &[GameEntry]) {
            let (menu, map) = build_menu(games);
            if let Ok(mut guard) = self.launch_map.lock() {
                *guard = map;
            }
            self.tray.set_menu(Some(Box::new(menu)));
        }

        pub fn try_recv(&self) -> Option<TrayAction> {
            self.rx.try_recv().ok()
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::TrayAction;
    use crate::core::types::GameEntry;
    use eframe::egui;

    pub struct TrayManager;

    impl TrayManager {
        pub fn new(
            _ctx: egui::Context,
            _games: &[GameEntry],
            _icon_rgba: Option<(Vec<u8>, u32, u32)>,
        ) -> Option<Self> {
            None
        }

        pub fn refresh_menu(&self, _games: &[GameEntry]) {}

        pub fn try_recv(&self) -> Option<TrayAction> {
            None
        }
    }
}

pub use platform::TrayManager;
