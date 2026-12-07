#[cfg(windows)]
use gpui::{
    App, AppContext, Application, Context, ParentElement, Render, Window, WindowOptions, div,
};

#[cfg(windows)]
struct Smoke;

#[cfg(windows)]
impl Render for Smoke {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        div().child("Highlight: проверка запуска GPUI")
    }
}

#[cfg(windows)]
fn main() {
    Application::new().run(|cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = cx.open_window(
            WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Highlight GPUI smoke".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Smoke),
        ) {
            eprintln!("Не удалось открыть окно GPUI: {error:#}");
            cx.quit();
        }
    });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Проверка GPUI предназначена для Windows.");
}
