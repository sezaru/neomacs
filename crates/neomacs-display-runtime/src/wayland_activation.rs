//! Moves the keyboard focus from one of our Wayland windows to another.
//!
//! `Window::focus_window` does nothing on Wayland. A client may only ask for
//! activation with a token, and compositors hand a usable one only to the
//! window that has the keyboard and names the event that gave it the keyboard.
//! GTK's `gtk_window_present` does the same.

use std::ptr::NonNull;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{BindError, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_keyboard, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};
use winit::window::Window;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ActivationError {
    #[error("the window has no Wayland handle")]
    Handle,
    #[error("the compositor offers no xdg-activation: {0}")]
    Unsupported(#[from] BindError),
    #[error("Wayland activation failed: {0}")]
    Protocol(String),
}

fn protocol_error(error: impl std::fmt::Display) -> ActivationError {
    ActivationError::Protocol(error.to_string())
}

/// The window that has the keyboard, and the serial of the event that said so.
#[derive(Debug)]
struct KeyboardFocus<S> {
    serial: u32,
    surface: S,
}

#[derive(Debug)]
struct Activation<S> {
    focus: Option<KeyboardFocus<S>>,
    token: Option<String>,
}

impl<S: PartialEq> Activation<S> {
    const fn new() -> Self {
        Self {
            focus: None,
            token: None,
        }
    }

    fn keyboard_entered(&mut self, serial: u32, surface: S) {
        self.focus = Some(KeyboardFocus { serial, surface });
    }

    fn keyboard_left(&mut self, surface: &S) {
        self.focus.take_if(|focus| focus.surface == *surface);
    }

    /// The window to ask from, unless none of ours has the keyboard or
    /// `target` already does.
    fn requester(&self, target: &S) -> Option<&KeyboardFocus<S>> {
        self.focus.as_ref().filter(|focus| focus.surface != *target)
    }
}

type State = Activation<wl_surface::WlSurface>;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter {
                serial, surface, ..
            } => state.keyboard_entered(serial, surface),
            wl_keyboard::Event::Leave { surface, .. } => state.keyboard_left(&surface),
            _ => {}
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore xdg_activation_v1::XdgActivationV1);

/// Give `window` the keyboard, provided that another of our windows has it.
pub(crate) fn activate(window: &dyn Window) -> Result<(), ActivationError> {
    let RawDisplayHandle::Wayland(display) = window
        .display_handle()
        .map_err(|_| ActivationError::Handle)?
        .as_raw()
    else {
        return Err(ActivationError::Handle);
    };
    let RawWindowHandle::Wayland(handle) = window
        .window_handle()
        .map_err(|_| ActivationError::Handle)?
        .as_raw()
    else {
        return Err(ActivationError::Handle);
    };
    // SAFETY: `window` keeps its `wl_display` and `wl_surface` alive for the
    // whole call, and every proxy made here is gone when it returns. A guest
    // backend does not disconnect the display.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    let target = unsafe { surface(&connection, handle.surface) }?;

    let (globals, mut queue) = registry_queue_init::<State>(&connection).map_err(protocol_error)?;
    let handle = queue.handle();
    let activation: xdg_activation_v1::XdgActivationV1 = globals.bind(&handle, 1..=1, ())?;
    let seat: wl_seat::WlSeat = match globals.bind(&handle, 3..=5, ()) {
        Ok(seat) => seat,
        Err(error) => {
            activation.destroy();
            return Err(error.into());
        }
    };
    // A new keyboard is told at once which of our windows has the focus.
    let keyboard = seat.get_keyboard(&handle, ());
    let result = request(&activation, &seat, &target, &mut queue);
    keyboard.release();
    if seat.version() >= wl_seat::REQ_RELEASE_SINCE {
        seat.release();
    }
    activation.destroy();
    connection.flush().map_err(protocol_error)?;
    result
}

fn request(
    activation: &xdg_activation_v1::XdgActivationV1,
    seat: &wl_seat::WlSeat,
    target: &wl_surface::WlSurface,
    queue: &mut EventQueue<State>,
) -> Result<(), ActivationError> {
    let mut state = State::new();
    queue.roundtrip(&mut state).map_err(protocol_error)?;
    let Some(focus) = state.requester(target) else {
        return Ok(());
    };
    let token = activation.get_activation_token(&queue.handle(), ());
    token.set_serial(focus.serial, seat);
    token.set_surface(&focus.surface);
    token.commit();
    let answered = queue.roundtrip(&mut state).map_err(protocol_error);
    token.destroy();
    answered?;
    if let Some(token) = state.token {
        activation.activate(token, target);
    }
    Ok(())
}

/// # Safety
/// `pointer` must be a live `wl_surface` of the display of `connection`.
unsafe fn surface(
    connection: &Connection,
    pointer: NonNull<std::ffi::c_void>,
) -> Result<wl_surface::WlSurface, ActivationError> {
    // SAFETY: promised by the caller.
    let id =
        unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), pointer.as_ptr().cast()) }
            .map_err(protocol_error)?;
    wl_surface::WlSurface::from_id(connection, id).map_err(protocol_error)
}

#[cfg(test)]
mod tests {
    use super::Activation;

    #[test]
    fn asks_only_from_another_window_that_has_the_keyboard() {
        let mut activation = Activation::new();
        assert!(activation.requester(&"left").is_none());

        activation.keyboard_entered(7, "right");
        let focus = activation.requester(&"left").expect("the right window");
        assert_eq!((focus.serial, focus.surface), (7, "right"));
        assert!(activation.requester(&"right").is_none());

        activation.keyboard_left(&"left");
        assert!(activation.requester(&"left").is_some());
        activation.keyboard_left(&"right");
        assert!(activation.requester(&"left").is_none());
    }
}
