//! Adapted from Longbridge GPUI Kit 0.12.0 (Apache-2.0).
//! DataStudio retains only the Mac desktop exports, actions and window helper.
//! See README.md for the build-time Metal configuration.

#[doc(hidden)]
pub use crate as gpui;
pub use ::gpui::*;
pub use ::gpui_base as base;
pub use ::gpui_component as component;
pub use ::gpui_kit_assets as assets;
pub use ::gpui_platform as platform;
pub use component::init;
pub use platform::application;

/// Defines unit actions without requiring consumers to depend on GPUI under the
/// crate name `gpui`.
///
/// GPUI's original macro spells its derive as `gpui::Action`, which does not
/// resolve when GPUI is consumed solely through this facade.
#[macro_export]
macro_rules! actions {
    ($namespace:path, [ $( $(#[$attr:meta])* $name:ident),* $(,)? ]) => {
        $(
            #[derive(
                ::std::clone::Clone,
                ::std::cmp::PartialEq,
                ::std::default::Default,
                ::std::fmt::Debug,
                $crate::Action
            )]
            #[action(namespace = $namespace)]
            $(#[$attr])*
            pub struct $name;
        )*
    };
    ([ $( $(#[$attr:meta])* $name:ident),* $(,)? ]) => {
        $(
            #[derive(
                ::std::clone::Clone,
                ::std::cmp::PartialEq,
                ::std::default::Default,
                ::std::fmt::Debug,
                $crate::Action
            )]
            $(#[$attr])*
            pub struct $name;
        )*
    };
}

pub fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> Result<(AnyWindowHandle, Entity<V>)> {
    let mut built = None;
    let window = cx.open_window(options, |window, cx| {
        configure_drawables(window);
        let view = build(window, cx);
        built = Some(view.clone());
        cx.new(|cx| base::Root::new(view, window, cx))
    })?;
    Ok((
        window.into(),
        built.expect("open_window ran its build closure"),
    ))
}

// Each additional full-resolution drawable can cost several MiB on Retina.
// Configure the existing layer before the first frame, including detached tabs.
fn configure_drawables(window: &Window) {
    use objc2_app_kit::NSView;
    use objc2_quartz_core::CAMetalLayer;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI calls the window builder on the AppKit main thread. The
    // borrowed handle keeps its NSView alive and the reference stays local.
    let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    if let Some(layer) = view.layer()
        && let Some(metal) = layer.downcast_ref::<CAMetalLayer>()
    {
        metal.setMaximumDrawableCount(2);
        debug_assert_eq!(metal.maximumDrawableCount(), 2);
    }
}
