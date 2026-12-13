//! Screenshot visibility and retry controls for Settings.
use super::*;

pub(crate) struct CaptureSnapshot {
    pub(crate) state: i32,
    pub(crate) toggle: &'static str,
    pub(crate) message: &'static str,
    pub(crate) retry: Option<&'static str>,
    pub(crate) focused: Option<bool>, // false: checkbox, true: retry
    pub(crate) bounds: [AutomationBounds; 3],
    pub(crate) enabled: bool,
}

pub(crate) struct CaptureCard {
    toggle: FocusHandle,
    retry: FocusHandle,
    bounds: [AutomationBounds; 3],
    state: (bool, bool, Option<bool>), // included, uncertain, failed request
    publish: Box<dyn Fn(Option<CaptureSnapshot>)>,
}

impl CaptureCard {
    pub(crate) fn new(cx: &Context<Settings>, publish: impl Fn(Option<CaptureSnapshot>) + 'static) -> Self {
        Self { toggle: cx.focus_handle().tab_stop(true).tab_index(isize::MAX - 1),
            retry: cx.focus_handle().tab_stop(true).tab_index(isize::MAX), bounds: Default::default(),
            state: Default::default(), publish: Box::new(publish) }
    }

    pub(super) fn command(&self, retry: bool) -> Option<SettingsCommand> {
        let (included, _, pending) = self.state;
        let target = if retry { pending } else if pending.is_none() { Some(!included) } else { None };
        target.map(SettingsCommand::Capture)
    }

    pub(super) fn focus_target(&self, retry: bool) -> Option<&FocusHandle> {
        if retry { self.state.2.map(|_| &self.retry) } else { Some(&self.toggle) }
    }

    pub(super) fn active_focus(&self, window: &Window) -> Option<bool> {
        if self.toggle.is_focused(window) { Some(false) }
        else if self.retry.is_focused(window) { Some(true) } else { None }
    }

    pub(super) fn sync(&mut self, state: (bool, bool, Option<bool>), focus_result: bool, window: &mut Window) {
        self.state = state;
        if focus_result || state.2.is_some() {
            window.focus(if state.2.is_some() { &self.retry } else { &self.toggle });
        }

    }

    fn label(language: Language) -> &'static str {
        language.text("Включать интерфейс Highlight в снимки экрана", "Include Highlight controls in screenshots")
    }

    fn detail(&self, language: Language) -> &'static str {
        let (_, uncertain, pending) = self.state;
        if uncertain {
            language.text("Не удалось подтвердить настройку. Интерфейс Highlight может попасть в снимок.", "Couldn’t confirm the setting. Highlight controls may appear in screenshots.")
        } else if pending.is_some() {
            language.text("Не удалось изменить настройку. Сохранено прежнее значение.", "Couldn’t change the setting. The previous value is still in effect.")
        } else {
            language.text("Если включить эту настройку, на снимках будут видны панель, палитра и подсказки. На черновики это не влияет.", "When this setting is on, the toolbar, palette and tooltips appear in screenshots. Drafts are not affected.")
        }
    }

    pub(super) fn snapshot(&self, language: Language, window: &Window, visible: bool, busy: bool) {
        let (included, uncertain, pending) = self.state;
        (self.publish)(visible.then(|| CaptureSnapshot { state: if uncertain { 2 } else { i32::from(included) },
            toggle: Self::label(language), message: self.detail(language),
            retry: pending.map(|_| language.text("Повторить", "Retry")), focused: self.active_focus(window),
            bounds: self.bounds.clone(), enabled: !busy }));
    }

    pub(super) fn render(&self, language: Language, colors: Colors, client: AutomationClientSize,
        cx: &mut Context<Settings>, window: &Window) -> Div {
        let (included, uncertain, pending) = self.state;
        let label = Self::label(language);
        let detail = self.detail(language);
        let toggle_action = cx.listener(|view, event: &gpui::ClickEvent, window, cx| {
            if matches!(event, gpui::ClickEvent::Mouse(_)) { view.capture_request(false, window, cx); }
        });
        let retry_action = cx.listener(|view, event: &gpui::ClickEvent, window, cx| {
            if matches!(event, gpui::ClickEvent::Mouse(_)) { view.capture_request(true, window, cx); }
        });
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let accent = if colors.contrast { colors.ink } else { rgb(if dark { 0x79bcff } else { 0x005a9e }).into() };
        let warning = if colors.contrast { colors.card } else { rgb(if dark { 0x483c22 } else { 0xfff4ce }).into() };
        let marked = included || uncertain;
        let focus_color = if colors.contrast { colors.ink } else { rgb(if dark { 0xffffff } else { 0x111111 }).into() };
        let retry_button = div().id("capture-retry").track_focus(&self.retry).relative().flex_none()
            .px(px(10.)).py(px(4.)).rounded(px(4.)).border_1().border_color(colors.stroke).bg(colors.card)
            .when(self.retry.is_focused(window), |button| button.child(focus_outline(focus_color)))
            .hover(move |e| e.bg(colors.hover))
            .active(move |e| e.bg(colors.pressed)).child(language.text("Повторить", "Retry"))
            .child(automation_geometry(self.bounds[2].clone(), px(1.), client)).on_click(retry_action);
        let detail = div().relative().min_w_0().child(detail)
            .child(automation_geometry(self.bounds[1].clone(), px(0.), client));
        let note = if pending.is_some() {
            div().flex().gap(px(12.)).mx(px(4.)).mt(px(8.)).mb(px(4.)).py(px(10.)).px(px(12.))
                .rounded(px(5.)).bg(warning).text_size(px(13.)).text_color(colors.ink)
                .when(window.viewport_size().width <= px(440.), |r| r.flex_col().items_start().gap(px(8.)))
                .when(window.viewport_size().width > px(440.), |r| r.items_center())
                .child(detail.flex_1()).child(retry_button)
        } else {
            div().pl(px(34.)).pr(px(4.)).text_size(px(12.)).text_color(colors.muted).child(detail)
        };
        div().flex().flex_none().flex_col().gap(px(6.))
            .child(section(language.text("Снимки экрана", "Screenshots")))
            .child(div().flex().flex_col().p(px(12.)).rounded(px(8.)).border_1()
                .border_color(colors.stroke).bg(colors.card)
                .child(div().id("capture-toggle").track_focus(&self.toggle).relative().flex().gap(px(10.))
                    .items_start().p(px(4.)).text_size(px(14.)).rounded(px(4.)).border_1().border_color(colors.card)
                    .hover(move |e| e.bg(colors.hover))
                    .active(move |e| e.bg(colors.pressed))
                    .child(div().flex_none().size(px(20.)).rounded(px(4.)).border_1()
                        .border_color(if marked { accent } else { colors.muted })
                        .when(marked, |e| e.bg(accent)).flex().items_center().justify_center()
                        .text_color(colors.card)
                        .when(uncertain, |e| e.child(div().w(px(10.)).h(px(2.)).bg(colors.card)))
                        .when(included && !uncertain, |e| e.font_weight(FontWeight::BOLD).child("✓")))
                    .child(div().min_w_0().child(label))
                    .when(self.toggle.is_focused(window), |row| row.child(focus_outline(focus_color)))
                    .child(automation_geometry(self.bounds[0].clone(), px(1.), client)).on_click(toggle_action))
                .child(note))
    }
}

fn focus_outline(color: Hsla) -> Div {
    // Paint inside the control without affecting its layout or UIA bounds.
    div().absolute().top(px(-1.)).right(px(-1.)).bottom(px(-1.)).left(px(-1.))
        .rounded(px(4.)).border_2().border_color(color)
}
