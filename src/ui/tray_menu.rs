use gpui::{Context, FocusHandle, Render, Window, WindowAppearance, div, prelude::*, px, rgb, svg};

use std::time::Instant;

use super::{
    automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry},
    menu_motion,
    settings::Language,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Settings,
    Exit,
    Dismiss,
}

#[derive(Clone, Copy)]
pub(crate) struct TrayItem {
    pub(crate) name: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) action: Action,
}

pub(crate) fn items(language: Language) -> [TrayItem; 2] {
    [
        TrayItem { name: language.text("Настройки", "Settings"), icon: "settings.svg", action: Action::Settings },
        TrayItem { name: language.text("Выход", "Exit"), icon: "exit.svg", action: Action::Exit },
    ]
}

#[cfg(test)]
#[test]
fn tray_item_order_keeps_labels_icons_and_actions_aligned() {
    let en = items(Language(false));
    let ru = items(Language(true));
    assert_eq!(en.map(|item| item.name), ["Settings", "Exit"]);
    assert_eq!(ru.map(|item| item.name), ["Настройки", "Выход"]);
    for menu in [en, ru] {
        assert_eq!(menu.map(|item| item.icon), ["settings.svg", "exit.svg"]);
        assert_eq!(menu.map(|item| item.action), [Action::Settings, Action::Exit]);
    }
}

pub(crate) struct TrayAutomationItem {
    pub(crate) item: TrayItem,
    pub(crate) focused: bool,
    pub(crate) bounds: AutomationBounds,
}

pub(crate) struct TrayMenu {
    language: Language,
    automation_bounds: [AutomationBounds; 2],
    client_size: AutomationClientSize,
    publish_automation: Box<dyn Fn(Option<[TrayAutomationItem; 2]>)>,
    focus: [FocusHandle; 2],
    dispatch: std::rc::Rc<dyn Fn(Action)>,
    unfocused_keys: Option<gpui::Subscription>,
    entrance: Option<(Option<Instant>, bool)>,
    awaiting_entrance: bool,
    automation_retired: bool,
    leaving: Option<(Instant, f32, f32)>,
    last_pose: (f32, f32),
}

impl TrayMenu {
    pub(crate) fn new(
        language: Language,
        animate: bool,
        client_size: AutomationClientSize,
        publish_automation: impl Fn(Option<[TrayAutomationItem; 2]>) + 'static,
        dispatch: impl Fn(Action) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = [cx.focus_handle(), cx.focus_handle()];
        window.focus(&focus[0]);
        let dispatch: std::rc::Rc<dyn Fn(Action)> = std::rc::Rc::new(dispatch);
        let send = dispatch.clone();
        let handles = focus.clone();
        let id = window.window_handle().window_id();
        // An unfocused GPUI window does not bubble key events through its view.
        let unfocused_keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != id
                || handles.iter().any(|handle| handle.is_focused(window))
            {
                return;
            }
            let mods = event.keystroke.modifiers;
            if mods.alt || mods.control || mods.platform { return; }
            match event.keystroke.key.as_str() {
                "up" | "down" | "tab" => window.focus(&handles[0]),
                "escape" => send(Action::Dismiss),
                "enter" | "space" => {},
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
        });
        Self {
            language,
            automation_bounds: Default::default(),
            client_size,
            publish_automation: Box::new(publish_automation),
            focus,
            dispatch,
            unfocused_keys: Some(unfocused_keys),
            entrance: None,
            awaiting_entrance: animate,
            automation_retired: false,
            leaving: None,
            last_pose: (0., if animate { 0. } else { 1. }),
        }
    }

    fn update_automation(&self, window: &Window) {
        (self.publish_automation)(self.automation_items(window));
    }

    fn automation_items(&self, window: &Window) -> Option<[TrayAutomationItem; 2]> {
        (!self.automation_retired && self.last_pose.1 > 0.).then(|| {
            let items = items(self.language);
            std::array::from_fn(|index| TrayAutomationItem {
                item: items[index],
                focused: self.focus[index].is_focused(window),
                bounds: self.automation_bounds[index].clone(),
            })
        })
    }

    pub(crate) fn start_entrance(&mut self, below: bool, cx: &mut Context<Self>) {
        self.awaiting_entrance = false;
        self.entrance = Some((None, below));
        cx.notify();
    }

    pub(crate) fn focus_automation_item(&self, action: Action, window: &mut Window) -> bool {
        if self.automation_retired || self.last_pose.1 <= 0. { return false; }
        let Some(index) = items(self.language).iter().position(|item| item.action == action) else { return false; };
        window.focus(&self.focus[index]);
        self.update_automation(window);
        self.focus[index].is_focused(window)
    }

    pub(crate) fn retire_automation(&mut self) {
        self.automation_retired = true;
        (self.publish_automation)(None);
    }

    pub(crate) fn start_exit(&mut self, cx: &mut Context<Self>) -> bool {
        let (offset, alpha) = self.last_pose;
        if alpha == 0. {
            return false;
        }
        self.unfocused_keys = None;
        self.entrance = None;
        self.leaving = Some((Instant::now(), offset, alpha));
        cx.notify();
        true
    }
}

impl Render for TrayMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (offset, alpha) = if let Some((start, offset, alpha)) = self.leaving {
            let elapsed = start.elapsed();
            if elapsed < menu_motion::FADE {
                window.on_next_frame(|window, _| window.refresh());
            }
            menu_motion::closing_pose(elapsed, (offset, alpha))
        } else if let Some((start, below)) = &mut self.entrance {
            let elapsed = start.get_or_insert_with(Instant::now).elapsed();
            let below = *below;
            if elapsed < menu_motion::ENTER {
                window.on_next_frame(|window, _| window.refresh());
            } else {
                self.entrance = None;
            }
            menu_motion::opening(elapsed, below)
        } else {
            (0., if self.awaiting_entrance { 0. } else { 1. })
        };
        self.last_pose = (offset, alpha);
        self.update_automation(window);
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let [background, text, border, hover] = if dark {
            [0x2b2b2b, 0xf5f5f5, 0x494949, 0x3b3b3b]
        } else {
            [0xffffff, 0x1b1b1b, 0xdbdbdb, 0xededed]
        }
        .map(rgb);
        let contrast = cx.try_global::<super::contrast::Contrast>().copied();
        let (background, text, border, hover) = contrast.map_or(
            (background, text, border, hover),
            |c| (rgb(c.surface), rgb(c.text), rgb(c.text), rgb(c.surface)),
        );
        let items = items(self.language);
        let row = |index: usize, TrayItem { name, icon, action }: TrayItem| {
            div()
                .id(("tray-item", index))
                .track_focus(&self.focus[index])
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(8.))
                .border_1()
                .border_color(background)
                .rounded(px(4.))
                .focus(move |e| e.border_color(text))
                .hover(move |e| if contrast.is_some() { e.underline() } else { e.bg(hover) })
                .on_click(cx.listener(move |view, event, _, _| {
                    if view.leaving.is_none() && matches!(event, gpui::ClickEvent::Mouse(_)) {
                        (view.dispatch)(action);
                    }
                }))
                .child(svg().path(icon).size(px(24.)).text_color(text))
                .child(name)
                .child(automation_geometry(self.automation_bounds[index].clone(), px(1.), self.client_size))
        };
        let menu = div()
            .id("tray-menu")
            .size_full()
            .flex()
            .flex_col()
            .p(px(4.))
            .relative()
            .top(px(offset))
            .opacity(alpha)
            .bg(background)
            .text_color(text)
            .border_1()
            .border_color(border)
            .rounded(px(8.))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .child(row(0, items[0]))
            .child(div().my(px(3.)).h(px(1.)).bg(border))
            .child(row(1, items[1]));
        div().size_full()
            .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if view.leaving.is_some() || mods.alt || mods.control || mods.platform {
                    return;
                }
                let index = view.focus.iter().position(|handle| handle.is_focused(window));
                match (event.keystroke.key.as_str(), index) {
                    ("up" | "down" | "tab", Some(index)) => {
                        window.focus(&view.focus[1 - index]);
                        view.update_automation(window);
                    }
                    ("escape", Some(_)) => (view.dispatch)(Action::Dismiss),
                    ("enter" | "space", Some(index)) if !event.is_held => {
                        (view.dispatch)(items[index].action);
                    }
                    ("enter" | "space", _) => {},
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(menu)
    }
}
