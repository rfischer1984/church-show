//! A native window showing a web page (the workspace), using the system web
//! view (WKWebView on macOS).
//!
//! The web view is added as a *child* of the window's own view. (Letting it
//! replace the content view frees winit's view, and winit then crashes the next
//! time the window loses focus.) So it has to be resized by hand: `fit`.

use std::rc::Rc;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

pub struct WebWindow {
    pub window: Rc<Window>,
    view: wry::WebView,
    /// Where the web view keeps its data (dropped after the view).
    _context: Option<Box<wry::WebContext>>,
}

fn bounds(window: &Window) -> wry::Rect {
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(0.0, 0.0).into(),
        size: wry::dpi::LogicalSize::new(size.width, size.height).into(),
    }
}

/// The logo as the window/taskbar icon (Windows; macOS uses the app bundle's icon).
pub fn app_icon() -> Option<winit::window::Icon> {
    if !cfg!(windows) {
        return None;
    }
    let img = image::load_from_memory(include_bytes!("../../../assets/icon-256.png")).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

impl WebWindow {
    /// `on_drop` gets files dragged in from Finder (return true = handled).
    pub fn open(
        el: &ActiveEventLoop,
        title: &str,
        url: &str,
        w: f64,
        h: f64,
        on_drop: Option<Box<dyn Fn(Vec<std::path::PathBuf>) + 'static>>,
    ) -> anyhow::Result<WebWindow> {
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(winit::dpi::LogicalSize::new(w, h))
            .with_min_inner_size(winit::dpi::LogicalSize::new(960.0, 600.0))
            .with_window_icon(app_icon());
        let window = Rc::new(el.create_window(attrs)?);
        // Windows: WebView2 would otherwise keep its data next to the .exe, which
        // isn't writable when installed under Program Files.
        let mut context = cfg!(windows).then(|| Box::new(wry::WebContext::new(Some(churchshow::platform::logs_dir().with_file_name("WebView2")))));
        let mut b = match context.as_deref_mut() {
            Some(c) => wry::WebViewBuilder::new_with_web_context(c),
            None => wry::WebViewBuilder::new(),
        };
        if let Some(cb) = on_drop {
            b = b.with_drag_drop_handler(move |e| match e {
                // Only real files from Finder; drags inside the page go to the page.
                wry::DragDropEvent::Enter { paths, .. } => !paths.is_empty(),
                wry::DragDropEvent::Drop { paths, .. } if !paths.is_empty() => {
                    cb(paths);
                    true
                }
                _ => false,
            });
        }
        let view = b
            .with_url(url)
            .with_bounds(bounds(&window))
            .with_background_color((20, 20, 22, 255))
            .with_focused(true)
            .build_as_child(&*window)?;
        window.focus_window();
        Ok(WebWindow { window, view, _context: context })
    }

    /// Keeps the web view filling the window (call on resize / scale change).
    pub fn fit(&self) {
        let _ = self.view.set_bounds(bounds(&self.window));
    }
}
