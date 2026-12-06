//! Pins `T-141`: `ComputedViewport` remains reachable as a plain value via `engine::core`, is
//! never populated in `Resources` by engine plugins, and `ViewportLayout::compute` is reachable
//! via `engine::render`. (`engine::prelude` omission is pinned at compile time by the
//! `compile_fail` doctest on `engine::prelude`.)

use engine::core::ComputedViewport;
use engine::glam::{IVec2, UVec2};
use engine::prelude::{App, Resources, ViewportConfig};

#[test]
fn computed_viewport_is_a_plain_value_in_engine_core_not_an_inserted_resource() {
    let cfg = ViewportConfig::default();
    let computed: ComputedViewport = cfg.compute_viewport(UVec2::new(1280, 720));
    assert_eq!(computed.logical_size, UVec2::new(640, 360));
    assert_eq!(computed.scale_factor, 2);
    assert_eq!(computed.dst_origin_px, IVec2::ZERO);
    assert_eq!(computed.dst_size_px, UVec2::new(1280, 720));

    let res = Resources::new();
    assert!(res.get::<ComputedViewport>().is_none());

    let mut app = App::default();
    #[cfg(feature = "platform")]
    app.add_plugin(engine::platform::PlatformPlugin::default());
    app.tick_frame();
    assert!(
        app.resources.get::<ComputedViewport>().is_none(),
        "no engine system inserts ComputedViewport into Resources"
    );

    #[cfg(feature = "render")]
    {
        let layout = engine::render::ViewportLayout::compute(&cfg, UVec2::new(1280, 720));
        assert_eq!(layout.logical_size, computed.logical_size);
        assert_eq!(layout.scale, computed.scale_factor);
    }
}
