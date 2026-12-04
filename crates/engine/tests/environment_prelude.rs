//! Facade smoke test: the world clock and environment are reachable through `engine::prelude`
//! and `engine::core` (ADR-0008).

use engine::core::web_time::Duration;
use engine::core::{WeatherState, world_space};
use engine::prelude::*;

#[test]
fn prelude_exposes_environment_types() {
    let mut app = App::new(AppConfig {
        worker_threads: Some(1),
        ..Default::default()
    });
    let clock = WorldClock::new(WorldTime::from_hour(0, 6.0)).with_day_length_secs(864.0);
    app.add_plugin(EnvironmentPlugin::new(clock).with_tick(ClockTick::Frame));
    app.tick_frame_with_dt(Duration::from_millis(100));

    let env = app.resources.get::<Environment>().unwrap();
    assert_eq!(env.clock().day, 0);
    assert!((env.clock().seconds_of_day - (6.0 * 3_600.0 + 10.0)).abs() < 1e-9);
    assert_eq!(*env.weather(), WeatherState::CLEAR);
    assert_eq!(env.revision(), 1);

    let l = world_space::light_direction(90.0, 30.0);
    assert!((l.length() - 1.0).abs() < 1e-6);
    assert!(l.x > 0.0 && l.z > 0.0);
}
