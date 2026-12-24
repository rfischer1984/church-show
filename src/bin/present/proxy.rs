//! How other threads (the workspace server, remote, menus) send events to the
//! show: through winit's event loop (the web workspace), or, with the native
//! workspace, through a queue the Slint event loop drains.

use crate::Ev;

#[derive(Clone)]
pub enum Proxy {
    Winit(winit::event_loop::EventLoopProxy<Ev>),
    #[cfg(feature = "native-workspace")]
    Queue(std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Ev>>>),
}

/// The show has stopped (its event loop is gone).
#[derive(Debug)]
pub struct Closed;

impl Proxy {
    pub fn send_event(&self, ev: Ev) -> Result<(), Closed> {
        match self {
            Proxy::Winit(p) => p.send_event(ev).map_err(|_| Closed),
            #[cfg(feature = "native-workspace")]
            Proxy::Queue(q) => {
                q.lock().unwrap_or_else(|e| e.into_inner()).push_back(ev);
                // Wake the loop; it drains the queue in `new_events`.
                slint::invoke_from_event_loop(|| {}).map_err(|_| Closed)
            }
        }
    }
}
