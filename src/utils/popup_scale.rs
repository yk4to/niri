use smithay::desktop::PopupKind;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_positioner::ConstraintAdjustment;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};
use smithay::wayland::compositor::{get_role, with_states};
use smithay::wayland::shell::xdg::{PopupCachedState, XdgPopupSurfaceData, XDG_POPUP_ROLE};

/// Client UI scales of a window and of its pop-ups, relative to the output scale.
///
/// A pop-up's location is in the units of its parent, so with two different scales the locations
/// along a chain of nested pop-ups cannot simply be added up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupScales {
    /// Window rule `scale-factor`.
    pub window: f64,
    /// Window rule `popups { scale-factor }`, or the same as `window` if unset.
    pub popup: f64,
}

impl Default for PopupScales {
    fn default() -> Self {
        Self {
            window: 1.,
            popup: 1.,
        }
    }
}

impl PopupScales {
    /// Scale that `popup` is drawn at.
    pub fn of(&self, popup: &PopupKind) -> f64 {
        match popup {
            PopupKind::Xdg(popup) => self.of_surface(popup.wl_surface()),
            // IME popups aren't affected by rules for regular popups.
            PopupKind::InputMethod(_) => self.window,
        }
    }

    /// Scale that the parent of `popup` is drawn at.
    pub fn of_parent(&self, popup: &PopupKind) -> f64 {
        parent_surface(popup).map_or(self.window, |parent| self.of_surface(&parent))
    }

    fn of_surface(&self, surface: &WlSurface) -> f64 {
        if is_xdg_popup(surface) && !is_web_content(surface) {
            self.popup
        } else {
            self.window
        }
    }

    /// Location of the parent of `popup` relative to the window geometry, in compositor units.
    pub fn parent_offset(&self, popup: &PopupKind) -> Point<f64, Logical> {
        let mut offset = Point::from((0., 0.));

        let mut surface = parent_surface(popup);
        while let Some(popup) = surface.filter(is_xdg_popup) {
            let (loc, parent) = with_states(&popup, |states| {
                let loc = states
                    .cached_state
                    .get::<PopupCachedState>()
                    .current()
                    .last_acked
                    .map(|c| c.state.geometry.loc)
                    .unwrap_or_default();
                let role = states.data_map.get::<XdgPopupSurfaceData>().unwrap();
                let parent = role.lock().unwrap().parent.clone();
                (loc, parent)
            });

            let scale = parent
                .as_ref()
                .map_or(self.window, |parent| self.of_surface(parent));
            offset += loc.to_f64().upscale(scale);
            surface = parent;
        }

        offset
    }

    /// Location of `popup` relative to the window geometry, in compositor units.
    pub fn offset(&self, popup: &PopupKind) -> Point<f64, Logical> {
        let loc = match popup {
            PopupKind::Xdg(popup) => popup.with_committed_state(|state| {
                state.map(|state| state.geometry.loc).unwrap_or_default()
            }),
            PopupKind::InputMethod(popup) => popup.location(),
        };
        self.parent_offset(popup) + loc.to_f64().upscale(self.of_parent(popup))
    }

    /// Location of the surface of `popup` relative to the window geometry, in compositor units.
    pub fn surface_offset(&self, popup: &PopupKind) -> Point<f64, Logical> {
        let scale = match popup {
            PopupKind::Xdg(_) => self.of(popup),
            // Smithay returns the location of the parent here.
            PopupKind::InputMethod(_) => self.of_parent(popup),
        };
        self.offset(popup) - popup.geometry().loc.to_f64().upscale(scale)
    }
}

fn parent_surface(popup: &PopupKind) -> Option<WlSurface> {
    match popup {
        PopupKind::Xdg(popup) => popup.get_parent_surface(),
        PopupKind::InputMethod(popup) => popup.get_parent().map(|parent| parent.surface.clone()),
    }
}

fn is_xdg_popup(surface: &WlSurface) -> bool {
    get_role(surface) == Some(XDG_POPUP_ROLE)
}

/// Whether this is Chromium's pop-up for web content, which is cut off at a scale of its own.
fn is_web_content(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        let role = states.data_map.get::<XdgPopupSurfaceData>().unwrap();
        let role = role.lock().unwrap();
        let state = role
            .server_pending
            .unwrap_or_else(|| role.current_server_state());
        state.positioner.constraint_adjustment == ConstraintAdjustment::FlipY
    })
}
